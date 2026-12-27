//! From a closed triangle mesh to grid cells: the grid's frame, which
//! 4 x 4 x 4 sub-cells of every cell are inside, distances to the surface and
//! the local wall thickness.
use std::collections::BTreeMap;

use reopenscad_geom::Mesh;
use reopenscad_solve::operator::{Index, NONE};
use reopenscad_solve::par::Par;

pub type V3 = [f64; 3];

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn mul(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
pub fn unit(a: V3) -> V3 {
    let n = norm(a);
    if n > 0.0 {
        mul(a, 1.0 / n)
    } else {
        a
    }
}

/// The grid: a turned, shifted box of cubic cells. Positions "in cells" are
/// measured from the box corner along the grid axes, in units of `h`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Columns are the grid axes, in assembly coordinates.
    pub r: [[f64; 3]; 3],
    /// The box corner, mm, along the grid axes.
    pub origin: V3,
    /// Cell size, mm.
    pub h: f64,
    /// Cells per grid axis.
    pub n: [usize; 3],
}

impl Frame {
    /// A direction from assembly to grid axes.
    pub fn vec_to_grid(&self, v: V3) -> V3 {
        [0, 1, 2].map(|a| self.r[0][a] * v[0] + self.r[1][a] * v[1] + self.r[2][a] * v[2])
    }
    pub fn vec_to_asm(&self, g: V3) -> V3 {
        [0, 1, 2].map(|i| self.r[i][0] * g[0] + self.r[i][1] * g[1] + self.r[i][2] * g[2])
    }
    /// A point from assembly coordinates (mm) to cells.
    pub fn to_cells(&self, p: V3) -> V3 {
        let g = self.vec_to_grid(p);
        [0, 1, 2].map(|a| (g[a] - self.origin[a]) / self.h)
    }
    pub fn to_asm(&self, c: V3) -> V3 {
        self.vec_to_asm([0, 1, 2].map(|a| self.origin[a] + c[a] * self.h))
    }
}

fn tri_normal_area(m: &Mesh, t: usize) -> (V3, f64) {
    let [a, b, c] = m.tri(t);
    let n = cross(sub(b, a), sub(c, a));
    let l = norm(n);
    (if l > 0.0 { mul(n, 1.0 / l) } else { n }, 0.5 * l)
}

/// Grid axes along the part's largest flat faces (the assembly axes when the
/// part has none, or when they already fit).
pub fn dominant_axes(m: &Mesh) -> [[f64; 3]; 3] {
    const ID: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    // Area per direction (sign ignored), directions rounded to 1e-4.
    let mut dirs: BTreeMap<[i32; 3], (f64, V3)> = BTreeMap::new();
    let mut total = 0.0;
    for t in 0..m.tris.len() {
        let (mut n, a) = tri_normal_area(m, t);
        if a == 0.0 {
            continue;
        }
        total += a;
        let mut key = n.map(|x| (x * 1e4).round() as i32);
        if key < [0, 0, 0] {
            key = key.map(|x| -x);
            n = mul(n, -1.0);
        }
        let e = dirs.entry(key).or_insert((0.0, n));
        e.0 += a;
    }
    let mut list: Vec<(f64, V3)> = dirs.into_values().collect();
    // Largest first; the map order breaks ties the same way every time.
    list.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    let Some(&(a1, n1)) = list.first() else { return ID };
    if a1 < 0.05 * total {
        return ID;
    }
    let n2 = list.iter().skip(1).find(|(a, n)| *a >= 0.02 * total && dot(*n, n1).abs() < 1e-3).map(|x| x.1);
    let n2 = match n2 {
        Some(n) => unit(sub(n, mul(n1, dot(n, n1)))),
        None => {
            // No second flat face: keep the assembly axis that is most square to the first.
            let mut best = (2.0, [0.0; 3]);
            for e in ID {
                if dot(e, n1).abs() < best.0 {
                    best = (dot(e, n1).abs(), e);
                }
            }
            unit(sub(best.1, mul(n1, dot(best.1, n1))))
        }
    };
    let n3 = cross(n1, n2);
    // Give each to the assembly axis it is closest to, pointing the positive way.
    let v = [n1, n2, n3];
    let mut cols = [[0.0; 3]; 3];
    let mut used = [false; 3];
    for (k, n) in v.iter().enumerate().take(2) {
        let mut best = (-1.0, 0);
        for a in 0..3 {
            if !used[a] && n[a].abs() > best.0 {
                best = (n[a].abs(), a);
            }
        }
        used[best.1] = true;
        cols[best.1] = if n[best.1] < 0.0 { mul(*n, -1.0) } else { *n };
        let _ = k;
    }
    let last = (0..3).find(|a| !used[*a]).unwrap();
    let (p, q) = ((last + 1) % 3, (last + 2) % 3);
    cols[last] = cross(cols[p], cols[q]);
    let mut r = [[0.0; 3]; 3];
    let mut near_id = true;
    for i in 0..3 {
        for a in 0..3 {
            r[i][a] = cols[a][i];
            near_id &= (r[i][a] - ID[i][a]).abs() < 1e-9;
        }
    }
    if near_id {
        ID
    } else {
        r
    }
}

/// The frame for cell size `h`: the box encloses the mesh, and on every grid
/// axis the largest flat face square to it lies on a cell boundary.
pub fn frame_for(m: &Mesh, axes: [[f64; 3]; 3], h: f64) -> Frame {
    let mut f = Frame { r: axes, origin: [0.0; 3], h, n: [1; 3] };
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let g: Vec<V3> = m.verts.iter().map(|v| f.vec_to_grid(*v)).collect();
    for t in &m.tris {
        for i in t {
            for a in 0..3 {
                lo[a] = lo[a].min(g[*i as usize][a]);
                hi[a] = hi[a].max(g[*i as usize][a]);
            }
        }
    }
    for a in 0..3 {
        // Area per plane offset among the triangles square to this axis.
        let mut planes: BTreeMap<i64, (f64, f64)> = BTreeMap::new();
        for t in 0..m.tris.len() {
            let (n, area) = tri_normal_area(m, t);
            let ng = f.vec_to_grid(n);
            if ng[a].abs() > 1.0 - 1e-9 {
                let p = g[m.tris[t][0] as usize][a];
                let e = planes.entry((p * 1e6).round() as i64).or_insert((0.0, p));
                e.0 += area;
            }
        }
        let mut anchor = lo[a];
        let mut best = 0.0;
        for (area, p) in planes.values() {
            if *area > best {
                best = *area;
                anchor = *p;
            }
        }
        let below = ((anchor - lo[a]) / h - 1e-9).ceil().max(0.0);
        f.origin[a] = anchor - below * h;
        f.n[a] = (((hi[a] - f.origin[a]) / h - 1e-9).ceil() as usize).max(1);
    }
    f
}

/// The solid cells of a part.
pub struct Vox {
    pub frame: Frame,
    /// In grid order (x fastest).
    pub cells: Vec<[u32; 3]>,
    /// Per cell: bit a + 4 (b + 4 c) set = that sub-cell's centre is inside.
    pub mask: Vec<u64>,
    /// Sum of the inside sub-cells, mm3.
    pub volume: f64,
}

/// Marks the sub-cells whose centre is inside the mesh. Exact in the sense of
/// a fixed, consistent tie rule: a closed mesh never leaks, whatever lies on
/// a sample line. Serial, so the same for any thread count.
pub fn voxelise(m: &Mesh, frame: Frame) -> Vox {
    let n = frame.n;
    let (sj, sk) = (4 * n[1], 4 * n[2]);
    // Vertices in sub-cell units.
    let v: Vec<V3> = m.verts.iter().map(|p| mul(frame.to_cells(*p), 4.0)).collect();
    let mut hits: Vec<(u32, f64, i8)> = Vec::new();
    for t in &m.tris {
        let p = [v[t[0] as usize], v[t[1] as usize], v[t[2] as usize]];
        let e1 = sub(p[1], p[0]);
        let e2 = sub(p[2], p[0]);
        let nrm = cross(e1, e2);
        if nrm[0] == 0.0 {
            continue;
        }
        let o = if nrm[0] > 0.0 { 1.0 } else { -1.0 };
        let ymin = p.iter().map(|q| q[1]).fold(f64::INFINITY, f64::min);
        let ymax = p.iter().map(|q| q[1]).fold(f64::NEG_INFINITY, f64::max);
        let zmin = p.iter().map(|q| q[2]).fold(f64::INFINITY, f64::min);
        let zmax = p.iter().map(|q| q[2]).fold(f64::NEG_INFINITY, f64::max);
        let j0 = ((ymin - 0.5).ceil().max(0.0)) as usize;
        let k0 = ((zmin - 0.5).ceil().max(0.0)) as usize;
        let j1 = ((ymax - 0.5).floor() as i64).min(sj as i64 - 1);
        let k1 = ((zmax - 0.5).floor() as i64).min(sk as i64 - 1);
        // Each edge from its lower end (by y, then z), so that the two
        // triangles on it compute the very same number.
        let mut edges = [([0.0; 2], [0.0; 2], 0.0); 3];
        for e in 0..3 {
            let (a, b) = (p[e], p[(e + 1) % 3]);
            let (a2, b2) = ([a[1], a[2]], [b[1], b[2]]);
            edges[e] = if a2 <= b2 { (a2, b2, o) } else { (b2, a2, -o) };
        }
        let mut k = k0 as i64;
        while k <= k1 {
            let pz = k as f64 + 0.5;
            let mut j = j0 as i64;
            while j <= j1 {
                let py = j as f64 + 0.5;
                let mut inside = true;
                for (lo, hi, s) in &edges {
                    let c = (hi[0] - lo[0]) * (pz - lo[1]) - (hi[1] - lo[1]) * (py - lo[0]);
                    // On the edge counts as left of it.
                    if (c >= 0.0) != (*s > 0.0) {
                        inside = false;
                        break;
                    }
                }
                if inside {
                    let x = p[0][0] - ((py - p[0][1]) * nrm[1] + (pz - p[0][2]) * nrm[2]) / nrm[0];
                    // Entering the solid when the face looks back along the line.
                    hits.push(((k as usize * sj + j as usize) as u32, x, if o > 0.0 { -1 } else { 1 }));
                }
                j += 1;
            }
            k += 1;
        }
    }
    hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.partial_cmp(&b.1).unwrap()).then(a.2.cmp(&b.2)));
    let mut start = vec![0u32; sj * sk + 1];
    for h in &hits {
        start[h.0 as usize + 1] += 1;
    }
    for i in 0..sj * sk {
        start[i + 1] += start[i];
    }
    let mut cells = Vec::new();
    let mut mask = Vec::new();
    let mut row = vec![0u64; n[0]];
    let mut count = 0u64;
    for ck in 0..n[2] {
        for cj in 0..n[1] {
            let (mut used_lo, mut used_hi) = (usize::MAX, 0usize);
            for bk in 0..4 {
                for bj in 0..4 {
                    let line = (4 * ck + bk) * sj + 4 * cj + bj;
                    let hs = &hits[start[line] as usize..start[line + 1] as usize];
                    let mut wind = 0i32;
                    let mut from = 0.0;
                    for (_, x, s) in hs {
                        let before = wind;
                        wind += *s as i32;
                        if before == 0 && wind != 0 {
                            from = *x;
                        } else if before != 0 && wind == 0 {
                            // Sub-cells with centre in [from, x).
                            let i0 = (from - 0.5).ceil().max(0.0) as i64;
                            let i1 = ((*x - 0.5).ceil() as i64).min(4 * n[0] as i64);
                            let mut i = i0;
                            while i < i1 {
                                let (ci, bi) = (i as usize / 4, i as usize % 4);
                                row[ci] |= 1u64 << (bi + 4 * (bj + 4 * bk));
                                used_lo = used_lo.min(ci);
                                used_hi = used_hi.max(ci);
                                i += 1;
                            }
                        }
                    }
                }
            }
            if used_lo == usize::MAX {
                continue;
            }
            for ci in used_lo..=used_hi {
                if row[ci] != 0 {
                    cells.push([ci as u32, cj as u32, ck as u32]);
                    mask.push(row[ci]);
                    count += row[ci].count_ones() as u64;
                    row[ci] = 0;
                }
            }
        }
    }
    Vox { frame, cells, mask, volume: count as f64 * (frame.h / 4.0).powi(3) }
}

/// Closest point of triangle `t` to `p` (Ericson).
pub fn closest_on_tri(p: V3, t: &[V3; 3]) -> V3 {
    let (a, b, c) = (t[0], t[1], t[2]);
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return add(a, mul(ab, d1 / (d1 - d3)));
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return add(a, mul(ac, d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return add(b, mul(sub(c, b), w));
    }
    let den = 1.0 / (va + vb + vc);
    add(a, add(mul(ab, vb * den), mul(ac, vc * den)))
}

/// Triangles in buckets, for "what is near this point".
pub struct TriGrid {
    tris: Vec<[V3; 3]>,
    class: Vec<u8>,
    lo: V3,
    size: f64,
    n: [usize; 3],
    start: Vec<u32>,
    items: Vec<u32>,
}

impl TriGrid {
    /// `class[t]` < 3 labels each triangle; `size` is the bucket edge.
    pub fn new(tris: Vec<[V3; 3]>, class: Vec<u8>, size: f64) -> TriGrid {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for t in &tris {
            for p in t {
                for a in 0..3 {
                    lo[a] = lo[a].min(p[a]);
                    hi[a] = hi[a].max(p[a]);
                }
            }
        }
        if tris.is_empty() {
            lo = [0.0; 3];
            hi = [0.0; 3];
        }
        // Keep the bucket count in hand for meshes much larger than `size`.
        let mut size = size;
        loop {
            let cnt: f64 = (0..3).map(|a| ((hi[a] - lo[a]) / size).floor() + 1.0).product();
            if cnt <= 4.0e6 {
                break;
            }
            size *= 1.26;
        }
        let n = [0, 1, 2].map(|a| ((hi[a] - lo[a]) / size).floor() as usize + 1);
        let mut g = TriGrid { tris, class, lo, size, n, start: Vec::new(), items: Vec::new() };
        let mut count = vec![0u32; n[0] * n[1] * n[2] + 1];
        for pass in 0..2 {
            for (ti, t) in g.tris.iter().enumerate() {
                let (b0, b1) = g.range(t);
                for z in b0[2]..=b1[2] {
                    for y in b0[1]..=b1[1] {
                        for x in b0[0]..=b1[0] {
                            let b = x + n[0] * (y + n[1] * z);
                            if pass == 0 {
                                count[b + 1] += 1;
                            } else {
                                g.items[count[b] as usize] = ti as u32;
                                count[b] += 1;
                            }
                        }
                    }
                }
            }
            if pass == 0 {
                for i in 0..count.len() - 1 {
                    count[i + 1] += count[i];
                }
                g.start = count.clone();
                g.items = vec![0; *count.last().unwrap() as usize];
            }
        }
        g
    }

    fn range(&self, t: &[V3; 3]) -> ([usize; 3], [usize; 3]) {
        let mut b0 = [0; 3];
        let mut b1 = [0; 3];
        for a in 0..3 {
            let lo = t.iter().map(|p| p[a]).fold(f64::INFINITY, f64::min);
            let hi = t.iter().map(|p| p[a]).fold(f64::NEG_INFINITY, f64::max);
            b0[a] = (((lo - self.lo[a]) / self.size).floor().max(0.0) as usize).min(self.n[a] - 1);
            b1[a] = (((hi - self.lo[a]) / self.size).floor().max(0.0) as usize).min(self.n[a] - 1);
        }
        (b0, b1)
    }

    /// Distance from `p` to the nearest triangle of each class, at most `cap`.
    pub fn nearest(&self, p: V3, cap: f64) -> [f64; 3] {
        let mut best = [cap; 3];
        if self.tris.is_empty() {
            return best;
        }
        let pb = [0, 1, 2].map(|a| ((p[a] - self.lo[a]) / self.size).floor() as i64);
        // How far outside the bucket box the point is: nothing is nearer.
        let mut out = 0.0f64;
        for a in 0..3 {
            let d = (self.lo[a] - p[a]).max(p[a] - (self.lo[a] + self.n[a] as f64 * self.size)).max(0.0);
            out = out.max(d);
        }
        if out >= cap {
            return best;
        }
        let rings = (cap / self.size).ceil() as i64 + 1;
        for r in 0..=rings {
            // Everything not yet looked at is at least (r - 1) buckets away.
            let reach = (r - 1).max(0) as f64 * self.size;
            if reach >= cap || best.iter().all(|b| *b <= reach) {
                break;
            }
            for z in pb[2] - r..=pb[2] + r {
                if z < 0 || z >= self.n[2] as i64 {
                    continue;
                }
                for y in pb[1] - r..=pb[1] + r {
                    if y < 0 || y >= self.n[1] as i64 {
                        continue;
                    }
                    let shell = (z - pb[2]).abs() == r || (y - pb[1]).abs() == r;
                    let step = if shell || r == 0 { 1 } else { 2 * r };
                    let mut x = pb[0] - r;
                    while x <= pb[0] + r {
                        if x >= 0 && x < self.n[0] as i64 {
                            let b = x as usize + self.n[0] * (y as usize + self.n[1] * z as usize);
                            for ti in &self.items[self.start[b] as usize..self.start[b + 1] as usize] {
                                let t = &self.tris[*ti as usize];
                                let d = norm(sub(p, closest_on_tri(p, t)));
                                let c = self.class[*ti as usize] as usize;
                                if d < best[c] {
                                    best[c] = d;
                                }
                            }
                        }
                        x += step;
                    }
                }
            }
        }
        best
    }

    /// Is any triangle within `d` of `p`?
    pub fn within(&self, p: V3, d: f64) -> bool {
        self.nearest(p, d * (1.0 + 1e-12) + 1e-300).iter().any(|b| *b <= d)
    }
}

/// Cells deeper than this many cells below the surface are not told apart.
pub const DEPTH_CAP: f64 = 6.0;

/// Per cell: distance in cells from the cell centre to the nearest surface of
/// each class (0 side walls, 1 faces that look up in the print, 2 faces that
/// look down). `reach` or more means: no such surface within `reach` cells.
pub fn depths(m: &Mesh, vox: &Vox, build_z: V3, reach: f64, par: &Par) -> Vec<[f32; 3]> {
    let bz = unit(vox.frame.vec_to_grid(build_z));
    let mut tris = Vec::with_capacity(m.tris.len());
    let mut class = Vec::with_capacity(m.tris.len());
    for t in 0..m.tris.len() {
        let p = m.tri(t).map(|q| vox.frame.to_cells(q));
        let n = unit(cross(sub(p[1], p[0]), sub(p[2], p[0])));
        let c = dot(n, bz);
        class.push(if c > 0.7071 { 1 } else if c < -0.7071 { 2 } else { 0 });
        tris.push(p);
    }
    let grid = TriGrid::new(tris, class, 2.0);
    let mut out = vec![[0f32; 3]; vox.cells.len()];
    par.chunks(&mut out, 1024, |k, chunk| {
        for (i, o) in chunk.iter_mut().enumerate() {
            let c = vox.cells[k * 1024 + i];
            let p = [c[0] as f64 + 0.5, c[1] as f64 + 0.5, c[2] as f64 + 0.5];
            *o = grid.nearest(p, reach).map(|d| d as f32);
        }
    });
    out
}

/// Local wall thickness per cell, in cells: the diameter of the largest ball
/// inside the part that contains the cell centre, within about one cell;
/// 2 x `DEPTH_CAP` where the part is thicker than that.
pub fn local_thickness(vox: &Vox, depth: &[[f32; 3]]) -> Vec<f32> {
    let n = vox.frame.n;
    let key = |q: [i64; 3]| q[0] as u64 + n[0] as u64 * (q[1] as u64 + n[1] as u64 * q[2] as u64);
    let keys: Vec<u64> = vox.cells.iter().map(|c| key([c[0] as i64, c[1] as i64, c[2] as i64])).collect();
    let index = Index::new(&keys, n[0] as u64 * n[1] as u64 * n[2] as u64);
    let d: Vec<f32> = depth.iter().map(|x| x[0].min(x[1]).min(x[2]).min(DEPTH_CAP as f32)).collect();
    let at = |q: [i64; 3]| -> u32 {
        if (0..3).any(|a| q[a] < 0 || q[a] >= n[a] as i64) {
            NONE
        } else {
            index.get(key(q))
        }
    };
    let mut thick: Vec<f32> = d.iter().map(|x| 2.0 * x).collect();
    for (c, q) in vox.cells.iter().enumerate() {
        let q = [q[0] as i64, q[1] as i64, q[2] as i64];
        let dc = d[c];
        // A cell paints its ball unless a neighbour's ball plainly holds it.
        let mut ridge = true;
        let mut peak = dc;
        'nb: for dz in -1..=1i64 {
            for dy in -1..=1i64 {
                for dx in -1..=1i64 {
                    if dx == 0 && dy == 0 && dz == 0 {
                        continue;
                    }
                    let m = at([q[0] + dx, q[1] + dy, q[2] + dz]);
                    if m == NONE {
                        continue;
                    }
                    let step = ((dx * dx + dy * dy + dz * dz) as f32).sqrt();
                    if d[m as usize] >= dc + 0.9 * step {
                        ridge = false;
                        break 'nb;
                    }
                }
            }
        }
        if !ridge {
            continue;
        }
        if dc >= DEPTH_CAP as f32 {
            // Deep inside: only the rim of the deep region needs to paint.
            let mut rim = false;
            for dz in -1..=1i64 {
                for dy in -1..=1i64 {
                    for dx in -1..=1i64 {
                        let m = at([q[0] + dx, q[1] + dy, q[2] + dz]);
                        rim |= m != NONE && d[m as usize] < DEPTH_CAP as f32;
                    }
                }
            }
            if !rim {
                continue;
            }
        }
        // The ridge lies between cell centres: place the top of the tent.
        for a in 0..3 {
            let mut e = [0i64; 3];
            e[a] = 1;
            let (p, m) = (at([q[0] + e[0], q[1] + e[1], q[2] + e[2]]), at([q[0] - e[0], q[1] - e[1], q[2] - e[2]]));
            let up = if p == NONE { 0.0 } else { d[p as usize] };
            let dn = if m == NONE { 0.0 } else { d[m as usize] };
            // A ridge across this axis: one side clearly lower, the other not higher than a tent allows.
            if up.min(dn) < dc - 0.25 && up.max(dn) < dc + 0.5 {
                peak = peak.max((0.5 * (dc + up.max(dn) + 1.0)).min(dc + 0.5));
            }
        }
        let peak = peak.min(DEPTH_CAP as f32);
        let r = peak.ceil() as i64;
        for dz in -r..=r {
            for dy in -r..=r {
                for dx in -r..=r {
                    let l2 = (dx * dx + dy * dy + dz * dz) as f32;
                    if l2.sqrt() > peak {
                        continue;
                    }
                    let m = at([q[0] + dx, q[1] + dy, q[2] + dz]);
                    if m != NONE && thick[m as usize] < 2.0 * peak {
                        thick[m as usize] = 2.0 * peak;
                    }
                }
            }
        }
    }
    thick
}

#[cfg(test)]
mod tests {
    use super::*;
    use reopenscad_geom::testkit::{cuboid, rotation, sphere, transform};

    const ID: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    #[test]
    fn box_on_the_grid_is_exact() {
        let m = cuboid([1.0, 2.0, 3.0], [6.0, 4.5, 4.0], 0);
        let v = voxelise(&m, frame_for(&m, dominant_axes(&m), 0.5));
        assert_eq!(v.cells.len(), 10 * 5 * 2);
        assert!(v.mask.iter().all(|x| *x == u64::MAX));
        assert!((v.volume - 12.5).abs() < 1e-9);
    }

    #[test]
    fn faces_on_sample_lines_do_not_leak() {
        // Faces exactly through sub-cell centres: every tie is decided the same way.
        let h = 0.5;
        let m = cuboid([h / 8.0, h / 8.0, h / 8.0], [3.0 + h / 8.0, 2.0 + h / 8.0, 1.0 + h / 8.0], 0);
        let mut f = frame_for(&m, ID, h);
        f.origin = [0.0; 3];
        f.n = [7, 5, 3];
        let v = voxelise(&m, f);
        assert!((v.volume - 6.0).abs() < 1e-9, "{}", v.volume);
    }

    #[test]
    fn ball_volume() {
        let m = sphere(10.0, 48, 24, 0);
        let v = voxelise(&m, frame_for(&m, dominant_axes(&m), 0.5));
        let e = v.volume / m.volume() - 1.0;
        assert!(e.abs() < 0.002, "{e}");
    }

    #[test]
    fn turned_box_gets_a_turned_grid() {
        let m = transform(&cuboid([0.0; 3], [8.0, 4.0, 2.0], 0), &rotation([0.3, 0.5, 0.81], 0.7), [3.0, -2.0, 1.0]);
        let axes = dominant_axes(&m);
        assert!(axes != ID);
        let v = voxelise(&m, frame_for(&m, axes, 0.5));
        // Up to rounding of the turned corners the cells are whole.
        let full = v.mask.iter().filter(|x| **x == u64::MAX).count();
        assert!((v.volume - 64.0).abs() < 0.3, "{}", v.volume);
        assert!(full >= 16 * 8 * 4 - 2 * (16 * 8 + 16 * 4 + 8 * 4), "{full} of {}", v.cells.len());
        // A ball has no flat face to follow.
        assert_eq!(dominant_axes(&sphere(5.0, 24, 12, 0)), ID);
    }

    fn thickness_of(m: &Mesh, h: f64, at: V3) -> f64 {
        let v = voxelise(m, frame_for(m, dominant_axes(m), h));
        let d = depths(m, &v, [0.0, 0.0, 1.0], DEPTH_CAP, &Par::new(2));
        let t = local_thickness(&v, &d);
        let c = v.frame.to_cells(at).map(|x| x.floor() as u32);
        let i = v.cells.iter().position(|q| *q == c).unwrap();
        t[i] as f64 * h
    }

    #[test]
    fn wall_thickness() {
        // Plates of 2, 2.4, 3 and 4.6 cells, read at the surface and inside.
        for cells in [2.0, 2.4, 3.0, 4.6] {
            let m = cuboid([0.0; 3], [20.0, 20.0, cells * 0.5], 0);
            for z in [0.1, cells * 0.25] {
                let t = thickness_of(&m, 0.5, [10.0, 10.0, z]);
                assert!((t / 0.5 - cells).abs() <= 0.75, "plate of {cells} cells reads {} at z {z}", t / 0.5);
            }
        }
        // A tube with a 3 mm wall, and a block thicker than the cap.
        let tube = crate::testparts::tube(5.0, 8.0, 6.0, 48);
        let t = thickness_of(&tube, 0.5, [6.5, 0.2, 3.0]);
        assert!((t - 3.0).abs() <= 0.5, "tube wall reads {t}");
        let block = cuboid([0.0; 3], [20.0, 20.0, 20.0], 0);
        assert_eq!(thickness_of(&block, 0.5, [10.0, 10.0, 0.2]), 2.0 * DEPTH_CAP * 0.5);
    }

    #[test]
    fn nearest_triangle() {
        let m = cuboid([0.0; 3], [10.0, 10.0, 10.0], 0);
        let tris: Vec<[V3; 3]> = (0..m.tris.len()).map(|t| m.tri(t)).collect();
        let g = TriGrid::new(tris, vec![0; 12], 1.0);
        assert!((g.nearest([5.0, 5.0, 2.0], 6.0)[0] - 2.0).abs() < 1e-12);
        assert!((g.nearest([5.0, 5.0, 13.0], 6.0)[0] - 3.0).abs() < 1e-12);
        assert_eq!(g.nearest([5.0, 5.0, 5.0], 3.0)[0], 3.0);
        assert!(g.within([-0.04, 5.0, 5.0], 0.05) && !g.within([-0.06, 5.0, 5.0], 0.05));
    }
}
