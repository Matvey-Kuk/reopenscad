//! Walls from a triangle mesh: every cell-to-cell link is cut with the exact
//! surface, so a wall thinner than a cell still blocks, and curved walls get
//! their true distance for interpolated bounce-back.
use crate::boundary::{Builder, Cut, TAG_FLUID};
use crate::collide::{C, OPP, Q};
use reopenscad_geom::Mesh;

/// Where the cells are in the world: interior cell (i, j, k) spans
/// `origin + [i, j, k] * dx` to `origin + [i+1, j+1, k+1] * dx`.
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    pub origin: [f64; 3],
    pub dx: f64,
    pub n: [usize; 3],
}

impl Grid {
    /// Smallest grid of cell size `dx` that covers the box.
    pub fn covering(lo: [f64; 3], hi: [f64; 3], dx: f64) -> Grid {
        let mut n = [1; 3];
        for a in 0..3 {
            n[a] = (((hi[a] - lo[a]) / dx) - 1e-9).ceil().max(1.0) as usize;
        }
        Grid { origin: lo, dx, n }
    }

    pub fn centre(&self, ijk: [i64; 3]) -> [f64; 3] {
        [
            self.origin[0] + (ijk[0] as f64 + 0.5) * self.dx,
            self.origin[1] + (ijk[1] as f64 + 0.5) * self.dx,
            self.origin[2] + (ijk[2] as f64 + 0.5) * self.dx,
        ]
    }

    /// Position in cell units: cell centres sit at whole numbers.
    pub fn to_cells(&self, p: [f64; 3]) -> [f64; 3] {
        [(p[0] - self.origin[0]) / self.dx - 0.5, (p[1] - self.origin[1]) / self.dx - 0.5, (p[2] - self.origin[2]) / self.dx - 0.5]
    }

    /// Interior cell that contains `p`, if any.
    pub fn cell_of(&self, p: [f64; 3]) -> Option<[usize; 3]> {
        let g = self.to_cells(p);
        let mut c = [0; 3];
        for a in 0..3 {
            let v = g[a].round();
            if v < 0.0 || v >= self.n[a] as f64 {
                return None;
            }
            c[a] = v as usize;
        }
        Some(c)
    }
}

/// What the voxeliser found, for the "thin wall" and "open surface" rules.
#[derive(Clone, Debug, Default)]
pub struct VoxelReport {
    pub solid_cells: usize,
    pub cut_links: usize,
    /// Links crossed twice with air at both ends: a wall thinner than the link.
    pub thin_links: usize,
    /// Thinnest such wall, measured along its link, in world units.
    pub thinnest: f64,
    pub thin_at: [f64; 3],
    /// Links whose crossing count contradicts their end cells: the mesh is
    /// not a closed surface there.
    pub odd_links: usize,
    /// The middle of the first such link, in world units.
    pub odd_at: [f64; 3],
}

/// A tiny fixed shift keeps cell centres off mesh vertices and edges.
const JITTER: [f64; 3] = [1.3e-6, 2.9e-6, 4.7e-6];

#[inline]
fn edge(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

/// Point in triangle with each edge owned by exactly one of the two
/// triangles that share it (the edge is evaluated in one fixed direction).
fn inside2(t: &[[f64; 2]; 3], p: [f64; 2]) -> bool {
    for e in 0..3 {
        let (mut a, mut b, c) = (t[e], t[(e + 1) % 3], t[(e + 2) % 3]);
        if (a[0], a[1]) > (b[0], b[1]) {
            std::mem::swap(&mut a, &mut b);
        }
        let side = edge(a, b, c);
        if side == 0.0 {
            return false;
        }
        let v = edge(a, b, p);
        if !(v * side > 0.0 || (v == 0.0 && side > 0.0)) {
            return false;
        }
    }
    true
}

/// Marks the cells inside `mesh` as solid body `body` and records every link
/// the surface cuts.
pub fn voxelise(b: &mut Builder, grid: &Grid, mesh: &Mesh, body: u16) -> VoxelReport {
    let n = [b.n[0] as i64, b.n[1] as i64, b.n[2] as i64];
    let s = b.s;
    let verts: Vec<[f64; 3]> = mesh
        .verts
        .iter()
        .map(|v| {
            let g = grid.to_cells(*v);
            [g[0] + JITTER[0], g[1] + JITTER[1], g[2] + JITTER[2]]
        })
        .collect();
    let in_box = |p: [i64; 3]| (0..3).all(|a| p[a] >= -1 && p[a] <= n[a]);
    let cell = |p: [i64; 3]| ((p[0] + 1) as usize) + s[0] * (((p[1] + 1) as usize) + s[1] * ((p[2] + 1) as usize));
    // (link key, position along the link)
    let mut hits: Vec<(u64, f32, u32)> = Vec::new();
    // (row = y + s1 * z, x position) of every crossing of an x line
    let mut xhits: Vec<(u32, f64)> = Vec::new();
    for i in (1..Q).step_by(2) {
        let d = [C[i][0] as i64, C[i][1] as i64, C[i][2] as i64];
        let p = (0..3).find(|a| d[*a] != 0).unwrap();
        debug_assert_eq!(d[p], 1);
        let (q1, q2) = ((p + 1) % 3, (p + 2) % 3);
        let (d1, d2) = (d[q1] as f64, d[q2] as f64);
        let (lo1, hi1) = (-n[p] - 2, n[q1] + n[p] + 2);
        let (lo2, hi2) = (-n[p] - 2, n[q2] + n[p] + 2);
        for (ti, t) in mesh.tris.iter().enumerate() {
            let v = [verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize]];
            let pr = [
                [v[0][q1] - d1 * v[0][p], v[0][q2] - d2 * v[0][p]],
                [v[1][q1] - d1 * v[1][p], v[1][q2] - d2 * v[1][p]],
                [v[2][q1] - d1 * v[2][p], v[2][q2] - d2 * v[2][p]],
            ];
            let a_lo = (pr[0][0].min(pr[1][0]).min(pr[2][0]).ceil() as i64).max(lo1);
            let a_hi = (pr[0][0].max(pr[1][0]).max(pr[2][0]).floor() as i64).min(hi1);
            let b_lo = (pr[0][1].min(pr[1][1]).min(pr[2][1]).ceil() as i64).max(lo2);
            let b_hi = (pr[0][1].max(pr[1][1]).max(pr[2][1]).floor() as i64).min(hi2);
            if a_lo > a_hi || b_lo > b_hi {
                continue;
            }
            let e1 = [v[1][0] - v[0][0], v[1][1] - v[0][1], v[1][2] - v[0][2]];
            let e2 = [v[2][0] - v[0][0], v[2][1] - v[0][1], v[2][2] - v[0][2]];
            let nn = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            let den = nn[p] + nn[q1] * d1 + nn[q2] * d2;
            if den == 0.0 {
                continue;
            }
            let nv0 = nn[0] * v[0][0] + nn[1] * v[0][1] + nn[2] * v[0][2];
            for ib in b_lo..=b_hi {
                for ia in a_lo..=a_hi {
                    if !inside2(&pr, [ia as f64, ib as f64]) {
                        continue;
                    }
                    let sp = (nv0 - nn[q1] * ia as f64 - nn[q2] * ib as f64) / den;
                    let s0 = sp.floor();
                    let frac = sp - s0;
                    let s0 = s0 as i64;
                    let mut a = [0i64; 3];
                    a[p] = s0;
                    a[q1] = ia + d[q1] * s0;
                    a[q2] = ib + d[q2] * s0;
                    let bb = [a[0] + d[0], a[1] + d[1], a[2] + d[2]];
                    if in_box(a) {
                        hits.push((cell(a) as u64 * 32 + i as u64, frac as f32, ti as u32));
                    }
                    if in_box(bb) {
                        hits.push((cell(bb) as u64 * 32 + OPP[i] as u64, (1.0 - frac) as f32, ti as u32));
                    }
                    if i == 1 && ia >= -1 && ia <= n[1] && ib >= -1 && ib <= n[2] {
                        xhits.push((((ia + 1) as usize + s[1] * (ib + 1) as usize) as u32, sp));
                    }
                }
            }
        }
    }
    // Inside or outside, by parity along x.
    xhits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut inside = vec![false; b.tag.len()];
    let mut rep = VoxelReport { thinnest: f64::INFINITY, ..Default::default() };
    let mut k = 0;
    while k < xhits.len() {
        let row = xhits[k].0;
        let mut e = k;
        while e < xhits.len() && xhits[e].0 == row {
            e += 1;
        }
        let mut j = k;
        for x in 0..s[0] {
            let gx = x as f64 - 1.0;
            while j < e && xhits[j].1 < gx {
                j += 1;
            }
            if (j - k) % 2 == 1 {
                let c = x + s[0] * row as usize;
                inside[c] = true;
                if b.tag[c] == TAG_FLUID {
                    b.tag[c] = body;
                    rep.solid_cells += 1;
                }
            }
        }
        k = e;
    }
    // Two crossings are a wall (not a clipped corner) when the two faces
    // look away from each other, within about 45 degrees.
    let normal = |t: u32| {
        let t = mesh.tris[t as usize];
        let v = [verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize]];
        let e1 = [v[1][0] - v[0][0], v[1][1] - v[0][1], v[1][2] - v[0][2]];
        let e2 = [v[2][0] - v[0][0], v[2][1] - v[0][1], v[2][2] - v[0][2]];
        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-300);
        [n[0] / l, n[1] / l, n[2] / l]
    };
    let facing = |a: u32, b: u32| {
        let (na, nb) = (normal(a), normal(b));
        na[0] * nb[0] + na[1] * nb[1] + na[2] * nb[2] < -0.7
    };
    // Nearest cut per link, thin walls, open surfaces.
    hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut k = 0;
    while k < hits.len() {
        let key = hits[k].0;
        let mut e = k;
        while e < hits.len() && hits[e].0 == key {
            e += 1;
        }
        let (c, i) = ((key / 32) as usize, (key % 32) as usize);
        b.cuts.push(Cut { key, q: hits[k].1.clamp(1e-3, 1.0), body });
        rep.cut_links += 1;
        if i % 2 == 1 {
            let x = (c % s[0]) as i64 + C[i][0] as i64;
            let y = ((c / s[0]) % s[1]) as i64 + C[i][1] as i64;
            let z = (c / (s[0] * s[1])) as i64 + C[i][2] as i64;
            if x >= 0 && y >= 0 && z >= 0 && x < s[0] as i64 && y < s[1] as i64 && z < s[2] as i64 {
                let nb = x as usize + s[0] * (y as usize + s[1] * z as usize);
                let count = e - k;
                if (count % 2 == 1) != (inside[c] != inside[nb]) {
                    if rep.odd_links == 0 {
                        let ijk = [(c % s[0]) as i64 - 1, ((c / s[0]) % s[1]) as i64 - 1, (c / (s[0] * s[1])) as i64 - 1];
                        let (p, q) = (grid.centre(ijk), grid.centre([ijk[0] + C[i][0] as i64, ijk[1] + C[i][1] as i64, ijk[2] + C[i][2] as i64]));
                        rep.odd_at = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0, (p[2] + q[2]) / 2.0];
                    }
                    rep.odd_links += 1;
                } else if count >= 2 && !inside[c] && !inside[nb] && facing(hits[k].2, hits[k + 1].2) {
                    rep.thin_links += 1;
                    let len = ((C[i][0].abs() + C[i][1].abs() + C[i][2].abs()) as f64).sqrt();
                    let t = (hits[k + 1].1 - hits[k].1) as f64 * len * grid.dx;
                    if t < rep.thinnest {
                        rep.thinnest = t;
                        let ijk = [(c % s[0]) as i64 - 1, ((c / s[0]) % s[1]) as i64 - 1, (c / (s[0] * s[1])) as i64 - 1];
                        rep.thin_at = grid.centre(ijk);
                    }
                }
            }
        }
        k = e;
    }
    rep
}

#[cfg(test)]
mod tests {
    use super::*;
    use reopenscad_geom::testkit;

    #[test]
    fn box_volume_and_cuts() {
        let grid = Grid { origin: [0.0; 3], dx: 1.0, n: [20, 20, 20] };
        let mut b = Builder::new(grid.n, [false; 3]);
        let m = testkit::cuboid([5.0, 6.0, 7.0], [12.0, 11.3, 14.0], 0);
        let r = voxelise(&mut b, &grid, &m, 2);
        // Cells whose centre is inside: 7 x 5 x 7.
        assert_eq!(r.solid_cells, 7 * 5 * 7);
        assert_eq!(r.odd_links, 0);
        assert_eq!(r.thin_links, 0);
        // The +y face at 11.3: cell centre 11.5 is outside, 0.2 from the wall.
        let c = b.cell(8, 11, 10);
        let cut = b.cuts.iter().find(|k| k.key == c as u64 * 32 + 4).unwrap();
        assert!((cut.q - 0.2).abs() < 1e-4, "{}", cut.q);
    }

    #[test]
    fn sphere_volume_and_thin_plate() {
        let grid = Grid { origin: [-16.0; 3], dx: 1.0, n: [32, 32, 32] };
        let mut b = Builder::new(grid.n, [false; 3]);
        let m = testkit::sphere(10.0, 48, 24, 0);
        let r = voxelise(&mut b, &grid, &m, 2);
        let v = r.solid_cells as f64;
        assert!((v / m.volume() - 1.0).abs() < 0.02, "{v} {}", m.volume());
        assert_eq!(r.odd_links, 0);
        // A plate 0.3 cells thick between cell centres: no solid cell, yet
        // every link across it is cut, and it is reported as thin.
        let mut b = Builder::new(grid.n, [false; 3]);
        let plate = testkit::cuboid([-12.0, -12.0, 0.1], [12.0, 12.0, 0.4], 0);
        let r = voxelise(&mut b, &grid, &plate, 2);
        assert_eq!(r.solid_cells, 0);
        assert!(r.thin_links > 24 * 24, "{}", r.thin_links);
        assert!((r.thinnest - 0.3).abs() < 1e-3, "{}", r.thinnest);
        assert_eq!(r.odd_links, 0);
    }

    /// Links whose crossings contradict their ends are counted, and the first is placed: here
    /// they all pass through the face a box has lost.
    #[test]
    fn links_that_disagree_are_placed() {
        let grid = Grid { origin: [0.0; 3], dx: 1.0, n: [20, 20, 20] };
        let mut b = Builder::new(grid.n, [false; 3]);
        let mut m = testkit::cuboid([4.3, 6.3, 5.3], [11.3, 11.3, 12.3], 0);
        // drop the two triangles of the top face
        let keep: Vec<usize> = (0..m.tris.len()).filter(|t| !(0..3).all(|k| m.verts[m.tris[*t][k] as usize][2] == 12.3)).collect();
        m.tris = keep.iter().map(|t| m.tris[*t]).collect();
        m.src = keep.iter().map(|t| m.src[*t]).collect();
        assert_eq!(m.tris.len(), 10);
        let r = voxelise(&mut b, &grid, &m, 2);
        assert!(r.odd_links > 0);
        let at = r.odd_at;
        assert!(at[0] > 3.3 && at[0] < 12.3 && at[1] > 5.3 && at[1] < 12.3 && (at[2] - 12.3).abs() <= 1.0, "{at:?}");
    }
}
