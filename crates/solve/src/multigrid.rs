//! Geometric multigrid V-cycle used as the preconditioner. Coarse grids halve
//! every axis that still has more than one cell. Coarse operators keep the
//! fine form (cell -> pooled 24 x 24 matrix), so one `Level` type serves all.
use std::collections::HashMap;

use crate::operator::{Level, Topo, NONE, VOID};
use crate::par::{axpy, dot, sub_from, Par, CHUNK};
use crate::pcg::Preconditioner;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Coarsening {
    /// Coarse cell matrix = P^T K P of its children (exact Galerkin).
    Galerkin,
    /// Coarse cell = the children's matrices averaged and rescaled to the
    /// doubled cell (the "filled-share-weighted average" of the first design).
    Rediscretised,
}

#[derive(Clone, Copy, Debug)]
pub struct MgOpts {
    pub coarsening: Coarsening,
    /// Chebyshev steps before and after the coarse correction.
    pub degree: usize,
    /// Smoother targets eigenvalues in [max / ratio, max].
    pub ratio: f64,
    /// Stop coarsening at or below this many dofs.
    pub coarsest: usize,
    pub cycle: Cycle,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cycle {
    /// One coarse solve per level.
    V,
    /// Two coarse solves per level.
    W,
    /// Two coarse solves per level, combined by conjugate gradients
    /// (Notay's K-cycle). Not a fixed linear operator: needs flexible CG.
    K,
}

impl Default for MgOpts {
    fn default() -> Self {
        MgOpts { coarsening: Coarsening::Galerkin, degree: 2, ratio: 10.0, coarsest: 600, cycle: Cycle::K }
    }
}

#[derive(Default)]
struct Work {
    x: Vec<f64>,
    b: Vec<f64>,
    r: Vec<f64>,
    d: Vec<f64>,
    /// W-cycle only: the first correction and the right-hand side, kept
    /// while the second coarse solve runs.
    y: Vec<f64>,
    s: Vec<f64>,
    /// K-cycle only: A times the two corrections.
    v1: Vec<f64>,
    v2: Vec<f64>,
}

pub struct Mg<'a> {
    fine: &'a Level,
    coarse: Vec<Level>,
    /// Per coarse level: the transfer from the level above it.
    xfer: Vec<Transfer>,
    /// Largest eigenvalue of D^-1 K per smoothed level.
    lmax: Vec<f64>,
    work: Vec<Work>,
    chol: Cholesky,
    opts: MgOpts,
}

impl<'a> Mg<'a> {
    pub fn new(fine: &'a Level, opts: MgOpts, par: &Par) -> Mg<'a> {
        let mut coarse: Vec<Level> = Vec::new();
        let mut xfer = Vec::new();
        loop {
            let cur = coarse.last().unwrap_or(fine);
            let small = cur.dofs() <= opts.coarsest;
            let can = match opts.coarsening {
                Coarsening::Galerkin => cur.topo.n.iter().any(|n| *n > 1),
                Coarsening::Rediscretised => cur.topo.n.iter().all(|n| *n > 1),
            };
            if small || !can {
                break;
            }
            let (lv, x) = coarsen(cur, opts.coarsening, coarse.is_empty(), par);
            coarse.push(lv);
            xfer.push(x);
        }
        let levels = coarse.len() + 1;
        let mut lmax = Vec::new();
        let mut work = Vec::new();
        for l in 0..levels {
            let lv = if l == 0 { fine } else { &coarse[l - 1] };
            let n = lv.dofs();
            let mut w = Work { x: vec![0.0; n], b: vec![0.0; n], ..Work::default() };
            if l + 1 < levels {
                w.r = vec![0.0; n];
                w.d = vec![0.0; n];
                if opts.cycle != Cycle::V && l > 0 {
                    w.y = vec![0.0; n];
                    w.s = vec![0.0; n];
                }
                if opts.cycle == Cycle::K && l > 0 {
                    w.v1 = vec![0.0; n];
                    w.v2 = vec![0.0; n];
                }
                lmax.push(largest_eigenvalue(lv, &mut w.r, &mut w.d, par));
            }
            work.push(w);
        }
        let chol = Cholesky::new(coarse.last().unwrap_or(fine));
        Mg { fine, coarse, xfer, lmax, work, chol, opts }
    }

    pub fn levels(&self) -> usize {
        self.coarse.len() + 1
    }

    /// Bytes of everything but the fine level.
    pub fn bytes(&self) -> usize {
        let lv: usize = self.coarse.iter().map(|l| l.bytes()).sum::<usize>() + self.xfer.iter().map(|x| x.bytes()).sum::<usize>();
        let w: usize = self.work.iter().map(|w| 8 * (w.x.len() + w.b.len() + w.r.len() + w.d.len() + w.y.len() + w.s.len() + w.v1.len() + w.v2.len())).sum();
        lv + w + self.chol.l.len() * 8
    }

    /// The coarsest matrix was singular: see `Solution::singular`.
    pub fn singular(&self) -> bool {
        self.chol.singular
    }

    pub fn coarse_levels(&self) -> &[Level] {
        &self.coarse
    }

    fn cycle(&mut self, l: usize, par: &Par) {
        let (head, tail) = self.work.split_at_mut(l + 1);
        let w = &mut head[l];
        if l == self.coarse.len() {
            self.chol.solve(&w.b, &mut w.x);
            return;
        }
        let lv = if l == 0 { self.fine } else { &self.coarse[l - 1] };
        let (lmax, o) = (self.lmax[l], self.opts);
        chebyshev(lv, lmax, &o, &w.b, &mut w.x, &mut w.r, &mut w.d, true, par);
        lv.apply(&w.x, &mut w.r, par);
        sub_from(&w.b, &mut w.r, par);
        restrict(&self.coarse[l], &self.xfer[l], &w.r, &mut tail[0].b, par);
        self.cycle(l + 1, par);
        if self.opts.cycle != Cycle::V && l + 1 < self.coarse.len() {
            let k = self.opts.cycle == Cycle::K;
            // Second coarse solve, on what the first left over.
            let (lc, w) = (&self.coarse[l], &mut self.work[l + 1]);
            w.y.copy_from_slice(&w.x);
            w.s.copy_from_slice(&w.b);
            let (mut rho1, mut alpha1) = (1.0, 1.0);
            if k {
                lc.apply(&w.y, &mut w.v1, par);
                rho1 = dot(&w.y, &w.v1, par);
                alpha1 = dot(&w.y, &w.s, par);
                if !(rho1 > 0.0) {
                    return self.finish(l, lmax, par);
                }
                let f = alpha1 / rho1;
                for ((b, s), v) in w.b.iter_mut().zip(&w.s).zip(&w.v1) {
                    *b = s - f * v;
                }
            } else {
                lc.apply(&w.x, &mut w.r, par);
                for ((b, s), r) in w.b.iter_mut().zip(&w.s).zip(&w.r) {
                    *b = s - r;
                }
            }
            self.cycle(l + 1, par);
            let (lc, w) = (&self.coarse[l], &mut self.work[l + 1]);
            if k {
                lc.apply(&w.x, &mut w.v2, par);
                let gamma = dot(&w.x, &w.v1, par);
                let beta = dot(&w.x, &w.v2, par);
                let alpha2 = dot(&w.x, &w.b, par);
                let rho2 = beta - gamma * gamma / rho1;
                // A second correction all but parallel to the first adds only rounding noise.
                let (c1, c2) = if rho2 > 1e-10 * beta && rho2.is_finite() {
                    (alpha1 / rho1 - gamma * alpha2 / (rho1 * rho2), alpha2 / rho2)
                } else {
                    (alpha1 / rho1, 0.0)
                };
                for (x, y) in w.x.iter_mut().zip(&w.y) {
                    *x = c1 * y + c2 * *x;
                }
            } else {
                for (x, y) in w.x.iter_mut().zip(&w.y) {
                    *x += y;
                }
            }
        }
        self.finish(l, lmax, par);
    }

    /// Adds the coarse correction of level l + 1 to level l and smooths.
    fn finish(&mut self, l: usize, lmax: f64, par: &Par) {
        let o = self.opts;
        let (head, tail) = self.work.split_at_mut(l + 1);
        let w = &mut head[l];
        let lv = if l == 0 { self.fine } else { &self.coarse[l - 1] };
        prolong_add(lv, &self.xfer[l], &tail[0].x, &mut w.x, par);
        chebyshev(lv, lmax, &o, &w.b, &mut w.x, &mut w.r, &mut w.d, false, par);
    }
}

impl Preconditioner for Mg<'_> {
    fn precondition(&mut self, r: &[f64], z: &mut [f64], par: &Par) {
        self.work[0].b.copy_from_slice(r);
        self.cycle(0, par);
        z.copy_from_slice(&self.work[0].x);
    }
    fn varies(&self) -> bool {
        self.opts.cycle == Cycle::K
    }
}

/// `degree` Chebyshev steps on D^-1 K. `zero`: x starts at 0 (saves a product).
#[allow(clippy::too_many_arguments)]
fn chebyshev(lv: &Level, lmax: f64, o: &MgOpts, b: &[f64], x: &mut [f64], r: &mut [f64], d: &mut [f64], zero: bool, par: &Par) {
    let (hi, lo) = (lmax, lmax / o.ratio);
    let (theta, delta) = (0.5 * (hi + lo), 0.5 * (hi - lo));
    let sigma = theta / delta;
    let mut rho = 1.0 / sigma;
    let dinv = &lv.dinv;
    if zero {
        x.fill(0.0);
        r.copy_from_slice(b);
    } else {
        lv.apply(x, r, par);
        sub_from(b, r, par);
    }
    let rr: &[f64] = r;
    par.chunks(d, 3 * CHUNK, |k, c| {
        let s = k * 3 * CHUNK;
        for (q, dq) in c.iter_mut().enumerate() {
            *dq = dinv[s + q] * rr[s + q] / theta;
        }
    });
    axpy(1.0, d, x, par);
    for _ in 1..o.degree {
        lv.apply(x, r, par);
        sub_from(b, r, par);
        let rho_new = 1.0 / (2.0 * sigma - rho);
        let (c1, c2) = (rho_new * rho, 2.0 * rho_new / delta);
        let rr: &[f64] = r;
        par.chunks(d, 3 * CHUNK, |k, c| {
            let s = k * 3 * CHUNK;
            for (q, dq) in c.iter_mut().enumerate() {
                *dq = c1 * *dq + c2 * dinv[s + q] * rr[s + q];
            }
        });
        axpy(1.0, d, x, par);
        rho = rho_new;
    }
}

/// Power iteration for the top eigenvalue of D^-1 K, with a safety margin.
fn largest_eigenvalue(lv: &Level, v: &mut [f64], w: &mut [f64], par: &Par) -> f64 {
    for (i, x) in v.iter_mut().enumerate() {
        let h = (i as u64).wrapping_mul(0x9E3779B97F4A7C15) >> 40;
        *x = if lv.dinv[i] != 0.0 { h as f64 / (1u64 << 24) as f64 - 0.5 } else { 0.0 };
    }
    let mut lam = 1.0;
    for _ in 0..12 {
        let nv = dot(v, v, par).sqrt();
        if nv == 0.0 {
            return 1.0;
        }
        lv.apply(v, w, par);
        for (i, x) in w.iter_mut().enumerate() {
            *x *= lv.dinv[i];
        }
        let nw = dot(w, w, par).sqrt();
        lam = nw / nv;
        for (a, b) in v.iter_mut().zip(w.iter()) {
            *a = b / nw;
        }
    }
    1.15 * lam
}

/// Linear interpolation between a level and the next coarser one.
pub struct Transfer {
    pub halved: [bool; 3],
    /// Per fine node: the coarse nodes it interpolates from (slot = bx + 2 by
    /// + 4 bz, bit set = the upper of the two along that axis), `NONE` = unused.
    up: Vec<[u32; 8]>,
    /// Per fine node: bit a set = between two coarse nodes along axis a.
    odd: Vec<u8>,
    /// Per coarse node: the fine nodes that interpolate from it
    /// (slot = dx + 3 dy + 9 dz, d = offset + 1), `NONE` = none there.
    down: Vec<[u32; 27]>,
}

impl Transfer {
    pub fn bytes(&self) -> usize {
        self.up.len() * 33 + self.down.len() * 108
    }
}

/// x_f += P x_c, then held dofs back to zero.
pub fn prolong_add(f: &Level, t: &Transfer, xc: &[f64], xf: &mut [f64], par: &Par) {
    par.chunks(xf, 3 * CHUNK, |ck, out| {
        let n0 = ck * CHUNK;
        for (q, o) in out.chunks_exact_mut(3).enumerate() {
            let n = n0 + q;
            let fx = f.fixed[n];
            if fx == 7 {
                continue;
            }
            let odd = t.odd[n];
            let w = 1.0 / (1u32 << odd.count_ones()) as f64;
            let mut acc = [0.0f64; 3];
            for (s, m) in t.up[n].iter().enumerate() {
                if s as u8 & !odd != 0 {
                    continue;
                }
                let m = 3 * *m as usize;
                acc[0] += w * xc[m];
                acc[1] += w * xc[m + 1];
                acc[2] += w * xc[m + 2];
            }
            for a in 0..3 {
                if fx >> a & 1 == 0 {
                    o[a] += acc[a];
                }
            }
        }
    });
}

/// b_c = P^T r_f, zero on held coarse dofs.
pub fn restrict(c: &Level, t: &Transfer, rf: &[f64], bc: &mut [f64], par: &Par) {
    par.chunks(bc, 3 * CHUNK, |ck, out| {
        let n0 = ck * CHUNK;
        for (q, o) in out.chunks_exact_mut(3).enumerate() {
            let n = n0 + q;
            let fx = c.fixed[n];
            if fx == 7 {
                o.fill(0.0);
                continue;
            }
            let mut acc = [0.0f64; 3];
            for (s, m) in t.down[n].iter().enumerate() {
                if *m == NONE {
                    continue;
                }
                let d = [s % 3, (s / 3) % 3, s / 9];
                let mut w = 1.0;
                for a in 0..3 {
                    if d[a] != 1 {
                        w *= 0.5;
                    }
                }
                let m = 3 * *m as usize;
                acc[0] += w * rf[m];
                acc[1] += w * rf[m + 1];
                acc[2] += w * rf[m + 2];
            }
            for a in 0..3 {
                o[a] = if fx >> a & 1 == 1 { 0.0 } else { acc[a] };
            }
        }
    });
}

/// Builds the next coarser level. `first`: `f` is the finest level, whose held
/// dofs are not yet folded into its matrices.
pub fn coarsen(f: &Level, mode: Coarsening, first: bool, par: &Par) -> (Level, Transfer) {
    let fnn = f.topo.n;
    let halved = [fnn[0] > 1, fnn[1] > 1, fnn[2] > 1];
    let nc = [0, 1, 2].map(|a| if halved[a] { fnn[a].div_ceil(2) } else { 1 });
    let galerkin = mode == Coarsening::Galerkin;
    // (coarse cell key, child slot, fine cell), sorted: children grouped by parent.
    let mut kids: Vec<(u64, u8, u32)> = f
        .topo
        .cell_ijk
        .iter()
        .enumerate()
        .map(|(fc, q)| {
            let mut cq = [0u32; 3];
            let mut s = 0u8;
            for a in 0..3 {
                if halved[a] {
                    cq[a] = q[a] / 2;
                    s |= ((q[a] & 1) as u8) << a;
                }
            }
            (Topo::cell_key(&nc, cq), s, fc as u32)
        })
        .collect();
    kids.sort_unstable();
    // Key of a coarse cell: its children's matrix, scale and held dofs.
    let mut ids: HashMap<[u32; 24], u32> = HashMap::new();
    let mut keys: Vec<[u32; 24]> = Vec::new();
    let mut cells: Vec<[u32; 3]> = Vec::new();
    let mut elem: Vec<u32> = Vec::new();
    let mut i = 0;
    while i < kids.len() {
        let ck = kids[i].0;
        let mut key = [0u32; 24];
        for s in 0..8 {
            key[3 * s] = VOID;
        }
        while i < kids.len() && kids[i].0 == ck {
            let (_, s, fc) = kids[i];
            let (s, fc) = (s as usize, fc as usize);
            key[3 * s] = f.elem[fc];
            key[3 * s + 1] = f.scale[fc].to_bits();
            if galerkin && first {
                let mut mask = 0u32;
                for (q, nq) in f.topo.cell_nodes[fc].into_iter().enumerate() {
                    mask |= (f.fixed[nq as usize] as u32) << (3 * q);
                }
                key[3 * s + 2] = mask;
            }
            i += 1;
        }
        let next = keys.len() as u32;
        let id = *ids.entry(key).or_insert(next);
        if id == next {
            keys.push(key);
        }
        elem.push(id);
        let (sx, sy) = (nc[0] as u64, nc[1] as u64);
        cells.push([(ck % sx) as u32, ((ck / sx) % sy) as u32, (ck / (sx * sy)) as u32]);
    }
    // One matrix per distinct key.
    let mut pool = vec![0.0f64; keys.len() * 576];
    par.chunks(&mut pool, 576, |id, out| {
        let key = &keys[id];
        for s in 0..8 {
            if key[3 * s] == VOID {
                continue;
            }
            let kf = &f.pool[key[3 * s] as usize * 576..][..576];
            let sc = f32::from_bits(key[3 * s + 1]) as f64;
            if galerkin {
                let mut wgt = [[0.0f64; 8]; 8];
                for (q, row) in wgt.iter_mut().enumerate() {
                    for (p, w) in row.iter_mut().enumerate() {
                        *w = 1.0;
                        for a in 0..3 {
                            let (sb, qb, pb) = (s >> a & 1, q >> a & 1, p >> a & 1);
                            let t = if halved[a] { 0.5 * (sb + qb) as f64 } else { qb as f64 };
                            *w *= if pb == 1 { t } else { 1.0 - t };
                        }
                    }
                }
                galerkin_add(out, kf, sc, &wgt, key[3 * s + 2]);
            } else {
                // Doubled cube of the same material: matrix x 2, share 1/8.
                for (o, k) in out.iter_mut().zip(kf) {
                    *o += 0.25 * sc * k;
                }
            }
        }
        for i in 0..24 {
            for j in i + 1..24 {
                let m = 0.5 * (out[i * 24 + j] + out[j * 24 + i]);
                out[i * 24 + j] = m;
                out[j * 24 + i] = m;
            }
        }
    });
    let topo = Topo::new(nc, cells);
    let cindex = topo.node_index();
    let findex = f.topo.node_index();
    let fs = [fnn[0] as u32 + 1, fnn[1] as u32 + 1, fnn[2] as u32 + 1];
    // Fine node -> its coarse sources.
    let mut up = vec![[NONE; 8]; f.nodes()];
    let mut odd = vec![0u8; f.nodes()];
    for (n, q) in f.topo.node_ijk.iter().enumerate() {
        let mut base = [0u32; 3];
        for a in 0..3 {
            if halved[a] {
                base[a] = q[a] / 2;
                odd[n] |= ((q[a] & 1) as u8) << a;
            } else {
                base[a] = q[a];
            }
        }
        for s in 0..8u8 {
            if s & !odd[n] != 0 {
                continue;
            }
            let cq = [0, 1, 2].map(|a| base[a] + (s >> a & 1) as u32);
            let m = cindex.get(Topo::node_key(&nc, cq));
            debug_assert!(m != NONE);
            up[n][s as usize] = m;
        }
    }
    // Coarse node -> the fine nodes around it.
    let mut down = vec![[NONE; 27]; topo.node_ijk.len()];
    for (n, q) in topo.node_ijk.iter().enumerate() {
        for s in 0..27 {
            let d = [s % 3, (s / 3) % 3, s / 9];
            let mut p = [0u32; 3];
            let mut ok = true;
            for a in 0..3 {
                if halved[a] {
                    let v = 2 * q[a] as i64 + d[a] as i64 - 1;
                    ok &= v >= 0 && v < fs[a] as i64;
                    p[a] = v as u32;
                } else {
                    ok &= d[a] == 1;
                    p[a] = q[a];
                }
            }
            if ok {
                down[n][s] = findex.get(Topo::node_key(&fnn, p));
            }
        }
    }
    let mut fixed = vec![0u8; topo.node_ijk.len()];
    if !galerkin {
        // A coarse node is held as the fine node it sits on.
        for (n, fx) in fixed.iter_mut().enumerate() {
            let m = down[n][13];
            *fx = if m == NONE { 7 } else { f.fixed[m as usize] };
        }
    }
    let scale = vec![1.0f32; elem.len()];
    (Level::build(topo, elem, scale, pool, fixed), Transfer { halved, up, odd, down })
}

/// out += s (M P)^T K (M P): `wgt[q][p]` weight of coarse node p at fine node q,
/// `mask` bit 3 q + a set = fine dof held.
fn galerkin_add(out: &mut [f64], kf: &[f64], s: f64, wgt: &[[f64; 8]; 8], mask: u32) {
    let mut t = [0.0f64; 576];
    for fi in 0..24 {
        for fq in 0..8 {
            for b in 0..3 {
                if mask >> (3 * fq + b) & 1 == 1 {
                    continue;
                }
                let kv = kf[fi * 24 + 3 * fq + b];
                if kv == 0.0 {
                    continue;
                }
                for cq in 0..8 {
                    let w = wgt[fq][cq];
                    if w != 0.0 {
                        t[fi * 24 + 3 * cq + b] += kv * w;
                    }
                }
            }
        }
    }
    for fq in 0..8 {
        for a in 0..3 {
            if mask >> (3 * fq + a) & 1 == 1 {
                continue;
            }
            let fi = 3 * fq + a;
            for cp in 0..8 {
                let w = wgt[fq][cp] * s;
                if w == 0.0 {
                    continue;
                }
                let row = &mut out[(3 * cp + a) * 24..][..24];
                for j in 0..24 {
                    row[j] += w * t[fi * 24 + j];
                }
            }
        }
    }
}

/// Dense Cholesky of the coarsest level's free dofs.
struct Cholesky {
    free: Vec<u32>,
    l: Vec<f64>,
    /// A pivot was not positive: the body is not held, or the element has
    /// zero-energy modes. Those dofs are frozen so the cycle can still run.
    singular: bool,
}

impl Cholesky {
    fn new(lv: &Level) -> Cholesky {
        let (free, mut a) = lv.dense();
        let m = free.len();
        assert!(m <= 6000, "coarsest level too large for a dense solve: {m} dofs");
        let mut singular = false;
        let top = (0..m).map(|j| a[j * m + j]).fold(0.0, f64::max);
        for j in 0..m {
            let mut d = a[j * m + j];
            for k in 0..j {
                d -= a[j * m + k] * a[j * m + k];
            }
            if d <= 1e-12 * top {
                singular = true;
                d = 1e30 * top.max(1.0);
            }
            let d = d.sqrt();
            a[j * m + j] = d;
            for i in j + 1..m {
                let mut s = a[i * m + j];
                let (ri, rj) = (&a[i * m..i * m + j], &a[j * m..j * m + j]);
                for k in 0..j {
                    s -= ri[k] * rj[k];
                }
                a[i * m + j] = s / d;
            }
        }
        Cholesky { free, l: a, singular }
    }

    fn solve(&self, b: &[f64], x: &mut [f64]) {
        let m = self.free.len();
        let l = &self.l;
        let mut y = vec![0.0f64; m];
        for i in 0..m {
            let mut s = b[self.free[i] as usize];
            for k in 0..i {
                s -= l[i * m + k] * y[k];
            }
            y[i] = s / l[i * m + i];
        }
        for i in (0..m).rev() {
            let mut s = y[i];
            for k in i + 1..m {
                s -= l[k * m + i] * y[k];
            }
            y[i] = s / l[i * m + i];
        }
        x.fill(0.0);
        for i in 0..m {
            x[self.free[i] as usize] = y[i];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::element::{element, Formulation};
    use crate::material::isotropic;

    /// The coarse operator equals P^T K P applied through the fine level.
    #[test]
    fn galerkin_identity() {
        let n = [5, 4, 1];
        let cells = 20;
        let ke = element(&isotropic(1000.0, 0.3), 1.0, Formulation::IncompatibleModes).k;
        let mut elem = vec![0u32; cells];
        let mut scale = vec![1.0f32; cells];
        elem[7] = VOID;
        scale[3] = 0.5;
        let mut fixed = vec![0u8; 6 * 5 * 2];
        fixed[0] = 7;
        fixed[13] = 2;
        fixed[40] = 5;
        let fine = Level::new(n, elem, scale, ke, fixed);
        let par = Par::new(1);
        let (c, t) = coarsen(&fine, Coarsening::Galerkin, true, &par);
        assert_eq!(c.topo.n, [3, 2, 1]);
        assert_eq!(t.halved, [true, true, false]);
        let mut xc = vec![0.0; c.dofs()];
        for (i, x) in xc.iter_mut().enumerate() {
            if c.dinv[i] != 0.0 {
                *x = ((i * 37) % 11) as f64 - 5.0;
            }
        }
        let mut yc = vec![0.0; c.dofs()];
        c.apply(&xc, &mut yc, &par);
        let mut xf = vec![0.0; fine.dofs()];
        prolong_add(&fine, &t, &xc, &mut xf, &par);
        let mut yf = vec![0.0; fine.dofs()];
        fine.apply(&xf, &mut yf, &par);
        let mut back = vec![0.0; c.dofs()];
        restrict(&c, &t, &yf, &mut back, &par);
        for i in 0..c.dofs() {
            assert!((back[i] - yc[i]).abs() < 1e-8 * ke_scale(&fine), "{i}: {} {}", back[i], yc[i]);
        }
    }

    /// Review finding 4: on a coarse level the held dofs are folded into the
    /// matrices, so a shift of all coarse nodes is not free. The matrix-free
    /// product must agree with the assembled matrix there.
    #[test]
    fn coarse_apply_keeps_the_clamp() {
        let ke = element(&isotropic(1000.0, 0.3), 1.0, Formulation::IncompatibleModes).k;
        let mut fixed = vec![0u8; 27];
        fixed[13] = 7;
        let mut fine = Level::new([2, 2, 2], vec![0; 8], vec![1.0; 8], ke, fixed);
        fine.rigid = true;
        let par = Par::new(1);
        let (c, _) = coarsen(&fine, Coarsening::Galerkin, true, &par);
        assert_eq!(c.nodes(), 8);
        let (free, a) = c.dense();
        let m = free.len();
        for shift in 0..3 {
            let mut x = vec![0.0; c.dofs()];
            for n in 0..8 {
                x[3 * n + shift] = 1.0;
            }
            let mut y = vec![0.0; c.dofs()];
            c.apply(&x, &mut y, &par);
            let energy: f64 = x.iter().zip(&y).map(|(a, b)| a * b).sum();
            assert!(energy > 1.0, "moving the block against its held centre must cost energy, got {energy}");
            for r in 0..m {
                let want: f64 = (0..m).map(|q| a[r * m + q] * x[free[q] as usize]).sum();
                assert!((want - y[free[r] as usize]).abs() < 1e-9 * a[0].abs());
            }
        }
        // The fine level, built from free elements, may use relative products:
        // they agree with the assembled matrix too.
        let (free, a) = fine.dense();
        let m = free.len();
        let mut x = vec![0.0; fine.dofs()];
        for (r, d) in free.iter().enumerate() {
            x[*d as usize] = 5.0 + ((r * 13) % 7) as f64;
        }
        let mut y = vec![0.0; fine.dofs()];
        fine.apply(&x, &mut y, &par);
        for r in 0..m {
            let want: f64 = (0..m).map(|q| a[r * m + q] * x[free[q] as usize]).sum();
            assert!((want - y[free[r] as usize]).abs() < 1e-9 * a[0].abs());
        }
    }

    fn ke_scale(l: &Level) -> f64 {
        l.pool[0].abs()
    }
}
