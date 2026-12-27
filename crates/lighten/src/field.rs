//! The design grid and the chain from design variables to printed density:
//! smoothing filter, sharpening, overhang rule, fixed cells; and its transpose.
use reopenscad_geom::Mesh;
use reopenscad_structure::voxel::Frame;

pub const NONE: u32 = u32::MAX;

/// The cells of the envelope, in grid order (x fastest).
pub struct Grid {
    pub frame: Frame,
    pub ijk: Vec<[u32; 3]>,
    /// Share of each cell inside the envelope.
    pub fill: Vec<f32>,
    /// Neighbours: -x +x -y +y -z +z.
    pub nb: Vec<[u32; 6]>,
    /// Grid axis the layers stack along, and whether it points up.
    pub up: usize,
    pub up_positive: bool,
    keys: Vec<u64>,
}

impl Grid {
    pub fn new(frame: Frame, ijk: Vec<[u32; 3]>, fill: Vec<f32>, build_z: [f64; 3]) -> Grid {
        let n = frame.n;
        let key = |q: [u32; 3]| q[0] as u64 + n[0] as u64 * (q[1] as u64 + n[1] as u64 * q[2] as u64);
        let keys: Vec<u64> = ijk.iter().map(|q| key(*q)).collect();
        debug_assert!(keys.windows(2).all(|w| w[0] < w[1]));
        let mut nb = vec![[NONE; 6]; ijk.len()];
        for (c, q) in ijk.iter().enumerate() {
            for a in 0..3 {
                for up in 0..2 {
                    if (up == 0 && q[a] == 0) || (up == 1 && q[a] as usize + 1 >= n[a]) {
                        continue;
                    }
                    let mut t = *q;
                    t[a] = if up == 1 { q[a] + 1 } else { q[a] - 1 };
                    if let Ok(m) = keys.binary_search(&key(t)) {
                        nb[c][2 * a + up] = m as u32;
                    }
                }
            }
        }
        let g = frame.vec_to_grid(build_z);
        let mut up = 0;
        for a in 1..3 {
            if g[a].abs() > g[up].abs() {
                up = a;
            }
        }
        Grid { up_positive: g[up] > 0.0, up, frame, ijk, fill, nb, keys }
    }

    pub fn len(&self) -> usize {
        self.ijk.len()
    }

    /// The cell at a grid position, if stored.
    pub fn at(&self, q: [i64; 3]) -> Option<usize> {
        let n = self.frame.n;
        for a in 0..3 {
            if q[a] < 0 || q[a] >= n[a] as i64 {
                return None;
            }
        }
        let key = q[0] as u64 + n[0] as u64 * (q[1] as u64 + n[1] as u64 * q[2] as u64);
        self.keys.binary_search(&key).ok()
    }

    /// The cell that holds a point given in assembly coordinates.
    pub fn cell_of(&self, p: [f64; 3]) -> Option<usize> {
        let c = self.frame.to_cells(p);
        self.at([c[0].floor() as i64, c[1].floor() as i64, c[2].floor() as i64])
    }

    pub fn centre(&self, c: usize) -> [f64; 3] {
        let q = self.ijk[c];
        self.frame.to_asm([q[0] as f64 + 0.5, q[1] as f64 + 0.5, q[2] as f64 + 0.5])
    }

    /// Layer number of a cell, 0 = lowest layer of the grid.
    pub fn layer(&self, c: usize) -> u32 {
        let k = self.ijk[c][self.up];
        if self.up_positive {
            k
        } else {
            self.frame.n[self.up] as u32 - 1 - k
        }
    }

    fn below(&self, c: usize) -> u32 {
        self.nb[c][2 * self.up + if self.up_positive { 0 } else { 1 }]
    }

    /// Which cells have their centre inside a closed mesh.
    pub fn inside(&self, m: &Mesh) -> Vec<bool> {
        self.inside_shifted(m, [0.0; 3])
    }

    /// The share of each cell inside a closed mesh, from 27 points in the cell.
    pub fn share(&self, m: &Mesh) -> Vec<f32> {
        let mut out = vec![0.0f32; self.len()];
        for k in 0..27 {
            let s = [k % 3, k / 3 % 3, k / 9].map(|i| (i as f64 - 1.0) / 3.0);
            for (c, inside) in self.inside_shifted(m, s).into_iter().enumerate() {
                if inside {
                    out[c] += 1.0 / 27.0;
                }
            }
        }
        out
    }

    /// Which cells have the point `s` cells off their centre inside a closed mesh.
    fn inside_shifted(&self, m: &Mesh, s: [f64; 3]) -> Vec<bool> {
        let n = self.frame.n;
        // Sample lines along x through cell centres, nudged off the grid so
        // that no line runs through a vertex or along an edge of a tidy mesh.
        let (dy, dz) = (1.37e-7, 2.71e-7);
        let v: Vec<[f64; 3]> = m.verts.iter().map(|p| self.frame.to_cells(*p)).map(|q| [q[0] - s[0], q[1] - s[1], q[2] - s[2]]).collect();
        let mut hits: Vec<(u64, f64)> = Vec::new();
        for t in &m.tris {
            let (a, b, c) = (v[t[0] as usize], v[t[1] as usize], v[t[2] as usize]);
            let area = (b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]);
            if area == 0.0 {
                continue;
            }
            let lo = |k: usize| a[k].min(b[k]).min(c[k]);
            let hi = |k: usize| a[k].max(b[k]).max(c[k]);
            let j0 = (lo(1) - 0.5).ceil().max(0.0) as i64;
            let j1 = ((hi(1) - 0.5).floor() as i64).min(n[1] as i64 - 1);
            let k0 = (lo(2) - 0.5).ceil().max(0.0) as i64;
            let k1 = ((hi(2) - 0.5).floor() as i64).min(n[2] as i64 - 1);
            for k in k0..=k1 {
                for j in j0..=j1 {
                    let (y, z) = (j as f64 + 0.5 + dy, k as f64 + 0.5 + dz);
                    let w0 = ((b[1] - y) * (c[2] - z) - (b[2] - z) * (c[1] - y)) / area;
                    let w1 = ((c[1] - y) * (a[2] - z) - (c[2] - z) * (a[1] - y)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    hits.push((j as u64 + n[1] as u64 * k as u64, w0 * a[0] + w1 * b[0] + w2 * c[0]));
                }
            }
        }
        hits.sort_by(|p, q| p.0.cmp(&q.0).then(p.1.total_cmp(&q.1)));
        let mut out = vec![false; self.len()];
        for (c, q) in self.ijk.iter().enumerate() {
            let line = q[1] as u64 + n[1] as u64 * q[2] as u64;
            let from = hits.partition_point(|h| h.0 < line);
            let x = q[0] as f64 + 0.5;
            let mut count = 0;
            for h in &hits[from..] {
                if h.0 != line || h.1 >= x {
                    break;
                }
                count += 1;
            }
            out[c] = count % 2 == 1;
        }
        out
    }
}

/// One smoothing pass per axis, `passes` times: weights 1/4, 1/2, 1/4.
/// Outside the envelope counts as empty along the axes where `empty` is set
/// (a member against a face is then judged like any other); elsewhere a
/// missing neighbour's share stays with the cell. Symmetric either way.
/// `reverse` runs the axes the other way round: the transpose.
pub fn smooth(g: &Grid, x: &[f32], passes: usize, reverse: bool, empty: [bool; 3]) -> Vec<f32> {
    let mut a = x.to_vec();
    let mut b = vec![0.0f32; x.len()];
    for _ in 0..passes {
        for s in 0..3 {
            let axis = if reverse { 2 - s } else { s };
            for c in 0..a.len() {
                let lo = g.nb[c][2 * axis];
                let hi = g.nb[c][2 * axis + 1];
                let out = if empty[axis] { 0.0 } else { a[c] };
                let l = if lo == NONE { out } else { a[lo as usize] };
                let h = if hi == NONE { out } else { a[hi as usize] };
                b[c] = 0.5 * a[c] + 0.25 * (l + h);
            }
            std::mem::swap(&mut a, &mut b);
        }
    }
    a
}

/// What a cell may be.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Free,
    /// Always solid.
    Keep,
    /// Always empty.
    Clear,
}

/// The settings of the chain.
#[derive(Clone)]
pub struct Chain {
    /// Smoothing passes of the density filter.
    pub passes: usize,
    /// Axes along which the filter takes the outside of the envelope as empty.
    pub empty: [bool; 3],
    /// Sharpness of the threshold.
    pub beta: f64,
    /// Where the threshold sits: 0.5 for the shape itself, higher for a thinned copy of it.
    pub eta: f64,
    /// Overhang rule: None, or the number of cells a side support must run
    /// straight down (1 = 45 degrees, 2 = 63.4, 3 = 71.6).
    pub overhang: Option<usize>,
    /// Walls against the outside: per cell, the cell on a face of the envelope
    /// whose value it takes (itself where it is free). Material within the
    /// least wall of a face is then there through the whole depth of the wall,
    /// or not at all. Empty: no cell is tied.
    pub link: Vec<u32>,
}

impl Chain {
    fn src(&self, c: usize) -> usize {
        if self.link.is_empty() {
            c
        } else {
            self.link[c] as usize
        }
    }
}

/// The ties for `Chain::link`: a free cell fewer than `need` cells behind a
/// face of the envelope, along a grid axis, follows the free cell on that face
/// (the nearest face; the first axis on a tie), where the envelope is at least
/// three times `need` cells thick along that line.
pub fn wall_links(g: &Grid, kind: &[Kind], need: usize) -> Vec<u32> {
    let mut link: Vec<u32> = (0..g.len() as u32).collect();
    if need < 2 {
        return link;
    }
    for c in 0..g.len() {
        if kind[c] != Kind::Free {
            continue;
        }
        let mut best = (need, c);
        for d in 0..6 {
            let (mut at, mut steps) = (c, 0);
            while steps < best.0 {
                let n = g.nb[at][d];
                if n == NONE {
                    // Only where the envelope is thick enough along this line
                    // for two walls and a space between them: in a plate not
                    // much thicker than two walls every cell would be tied.
                    let (mut back, mut run) = (c, steps + 1);
                    while run < 3 * need {
                        let m = g.nb[back][d ^ 1];
                        if m == NONE {
                            break;
                        }
                        back = m as usize;
                        run += 1;
                    }
                    if run >= 3 * need {
                        best = (steps, at);
                    }
                    break;
                }
                at = n as usize;
                steps += 1;
            }
        }
        if best.0 > 0 && best.0 < need && kind[best.1] == Kind::Free {
            link[c] = best.1 as u32;
        }
    }
    link
}

const SMAX_P: f64 = 40.0;
const SMIN_EPS: f64 = 1e-4;

fn sharpen(x: f64, beta: f64, eta: f64) -> (f64, f64) {
    let t0 = (eta * beta).tanh();
    let t1 = ((1.0 - eta) * beta).tanh();
    let t = (beta * (x - eta)).tanh();
    ((t0 + t) / (t0 + t1), beta * (1.0 - t * t) / (t0 + t1))
}

/// The supports of a cell in the layer below: values and the cells they come from.
fn supports(g: &Grid, xi: &[f32], c: usize, run: usize) -> ([f64; 5], [u32; 5]) {
    let mut v = [0.0f64; 5];
    let mut from = [NONE; 5];
    let b = g.below(c);
    if b != NONE {
        v[0] = xi[b as usize] as f64;
        from[0] = b;
    }
    let mut k = 1;
    for a in 0..3 {
        if a == g.up {
            continue;
        }
        for side in 0..2 {
            let l = g.nb[c][2 * a + side];
            if l != NONE {
                // The weakest of `run` cells straight down from the side neighbour's lower cell.
                let mut d = g.below(l as usize);
                let mut worst = (f64::INFINITY, NONE);
                for i in 0..run {
                    if d == NONE {
                        break;
                    }
                    if (xi[d as usize] as f64) < worst.0 {
                        worst = (xi[d as usize] as f64, d);
                    }
                    // Enough cells, or the build plate is right below.
                    if i + 1 == run || g.layer(d as usize) == 0 {
                        break;
                    }
                    let next = g.below(d as usize);
                    if next == NONE {
                        worst = (0.0, NONE);
                        break;
                    }
                    d = next;
                }
                if worst.1 != NONE {
                    v[k] = worst.0;
                    from[k] = worst.1;
                }
            }
            k += 1;
        }
    }
    (v, from)
}

fn smax(v: &[f64; 5]) -> (f64, [f64; 5]) {
    let q = SMAX_P + (5.0f64).ln() / (0.5f64).ln();
    let sum: f64 = v.iter().map(|s| s.powf(SMAX_P)).sum();
    if !(sum > 1e-280) {
        return (0.0, [0.0; 5]);
    }
    let b = sum.powf(1.0 / q);
    let k = SMAX_P / q * sum.powf(1.0 / q - 1.0);
    (b, [0, 1, 2, 3, 4].map(|i| k * v[i].powf(SMAX_P - 1.0)))
}

fn smin(x: f64, b: f64) -> (f64, f64, f64) {
    let r = ((x - b) * (x - b) + SMIN_EPS).sqrt();
    (0.5 * (x + b - r + SMIN_EPS.sqrt()), 0.5 * (1.0 - (x - b) / r), 0.5 * (1.0 + (x - b) / r))
}

/// Cells sorted by layer, lowest first (stable).
pub fn by_layer(g: &Grid) -> Vec<u32> {
    let mut o: Vec<u32> = (0..g.len() as u32).collect();
    o.sort_by_key(|c| g.layer(*c as usize));
    o
}

/// Printed density of every cell from the design variables.
pub fn forward(g: &Grid, ch: &Chain, kind: &[Kind], order: &[u32], x: &[f32]) -> Vec<f32> {
    let xt = smooth(g, x, ch.passes, false, ch.empty);
    let mut rho: Vec<f32> = (0..xt.len()).map(|c| sharpen(xt[ch.src(c)] as f64, ch.beta, ch.eta).0 as f32).collect();
    let fix = |rho: &mut [f32], c: usize| match kind[c] {
        Kind::Keep => rho[c] = 1.0,
        Kind::Clear => rho[c] = 0.0,
        Kind::Free => {}
    };
    match ch.overhang {
        None => {
            for c in 0..rho.len() {
                fix(&mut rho, c);
            }
        }
        Some(run) => {
            for &c in order {
                let c = c as usize;
                if kind[c] == Kind::Free && g.layer(c) > 0 {
                    let (v, _) = supports(g, &rho, c, run);
                    rho[c] = smin(rho[c] as f64, smax(&v).0).0.clamp(0.0, 1.0) as f32;
                }
                fix(&mut rho, c);
            }
        }
    }
    rho
}

/// Turns d(objective)/d(printed density) into d(objective)/d(design variable).
/// `rho` is the result of `forward` for the same `x`.
pub fn backward(g: &Grid, ch: &Chain, kind: &[Kind], order: &[u32], x: &[f32], rho: &[f32], d_rho: &[f64]) -> Vec<f32> {
    let xt = smooth(g, x, ch.passes, false, ch.empty);
    let mut lam: Vec<f64> = d_rho.to_vec();
    if let Some(run) = ch.overhang {
        for &c in order.iter().rev() {
            let c = c as usize;
            if kind[c] != Kind::Free {
                lam[c] = 0.0;
                continue;
            }
            if g.layer(c) == 0 {
                continue;
            }
            // The lower layers of `rho` are final values; this cell's own value before the rule is recomputed.
            let own = sharpen(xt[ch.src(c)] as f64, ch.beta, ch.eta).0;
            let (v, from) = supports(g, rho, c, run);
            let (b, db) = smax(&v);
            let (_, d_own, d_b) = smin(own, b);
            for i in 0..5 {
                if from[i] != NONE {
                    lam[from[i] as usize] += lam[c] * d_b * db[i];
                }
            }
            lam[c] *= d_own;
        }
    }
    let mut t = vec![0.0f32; x.len()];
    for c in 0..x.len() {
        if kind[c] == Kind::Free {
            let m = ch.src(c);
            t[m] += (lam[c] * sharpen(xt[m] as f64, ch.beta, ch.eta).1) as f32;
        }
    }
    smooth(g, &t, ch.passes, true, ch.empty)
}
