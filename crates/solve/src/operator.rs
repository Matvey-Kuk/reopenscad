//! Matrix-free stiffness operator on one grid level. Only solid cells and the
//! nodes they touch are stored. A cell names a 24 x 24 matrix in the level's
//! pool and a scale. Rows are formed by gathering to a node from its 8 cells,
//! so chunks of nodes are written without races.
//!
//! Invariant: every vector is zero at held dofs; `apply` keeps it.
use std::collections::HashMap;

use crate::par::{dot_seq, Par, CHUNK};

pub const VOID: u32 = u32::MAX;
pub const NONE: u32 = u32::MAX;
/// A pool matrix gets a node stencil when at least this many cells use it.
const STENCIL_MIN_USE: u32 = 64;

/// Finds the index of a grid position among the stored ones.
pub enum Index {
    Dense(Vec<u32>),
    Hash(HashMap<u64, u32>),
}

impl Index {
    /// `keys` ascending; `span` = number of possible keys.
    pub fn new(keys: &[u64], span: u64) -> Index {
        if span <= 16 * keys.len() as u64 + (1 << 20) {
            let mut v = vec![NONE; span as usize];
            for (i, k) in keys.iter().enumerate() {
                v[*k as usize] = i as u32;
            }
            Index::Dense(v)
        } else {
            Index::Hash(keys.iter().enumerate().map(|(i, k)| (*k, i as u32)).collect())
        }
    }
    #[inline]
    pub fn get(&self, key: u64) -> u32 {
        match self {
            Index::Dense(v) => v[key as usize],
            Index::Hash(h) => h.get(&key).copied().unwrap_or(NONE),
        }
    }
}

/// Which cells exist and which nodes they share. Cells and nodes are numbered
/// in grid order (x fastest), whatever the storage.
pub struct Topo {
    /// Cells per axis of the enclosing box.
    pub n: [usize; 3],
    pub cell_ijk: Vec<[u32; 3]>,
    /// Local node q = bx + 2 by + 4 bz.
    pub cell_nodes: Vec<[u32; 8]>,
    pub node_ijk: Vec<[u32; 3]>,
    /// The cell at offset d = bx + 2 by + 4 bz (bit 0: the cell below, 1: above), or `NONE`.
    pub node_cells: Vec<[u32; 8]>,
}

impl Topo {
    pub fn cell_key(n: &[usize; 3], q: [u32; 3]) -> u64 {
        q[0] as u64 + n[0] as u64 * (q[1] as u64 + n[1] as u64 * q[2] as u64)
    }
    pub fn node_key(n: &[usize; 3], q: [u32; 3]) -> u64 {
        q[0] as u64 + (n[0] as u64 + 1) * (q[1] as u64 + (n[1] as u64 + 1) * q[2] as u64)
    }

    /// `cells` in grid order, no repeats.
    pub fn new(n: [usize; 3], cell_ijk: Vec<[u32; 3]>) -> Topo {
        debug_assert!(cell_ijk.windows(2).all(|w| Topo::cell_key(&n, w[0]) < Topo::cell_key(&n, w[1])));
        let span = (n[0] as u64 + 1) * (n[1] as u64 + 1) * (n[2] as u64 + 1);
        let corner = |c: [u32; 3], q: usize| [c[0] + (q & 1) as u32, c[1] + (q >> 1 & 1) as u32, c[2] + (q >> 2 & 1) as u32];
        let dense = span <= 16 * 8 * cell_ijk.len() as u64 + (1 << 20);
        let mut node_ijk: Vec<[u32; 3]> = Vec::new();
        let index;
        if dense {
            let mut mark = vec![NONE; span as usize];
            for c in &cell_ijk {
                for q in 0..8 {
                    mark[Topo::node_key(&n, corner(*c, q)) as usize] = 0;
                }
            }
            let (sx, sy) = (n[0] as u64 + 1, n[1] as u64 + 1);
            for (key, m) in mark.iter_mut().enumerate() {
                if *m == 0 {
                    *m = node_ijk.len() as u32;
                    let key = key as u64;
                    node_ijk.push([(key % sx) as u32, ((key / sx) % sy) as u32, (key / (sx * sy)) as u32]);
                }
            }
            index = Index::Dense(mark);
        } else {
            let mut keys: Vec<u64> = Vec::with_capacity(8 * cell_ijk.len());
            for c in &cell_ijk {
                for q in 0..8 {
                    keys.push(Topo::node_key(&n, corner(*c, q)));
                }
            }
            keys.sort_unstable();
            keys.dedup();
            let (sx, sy) = (n[0] as u64 + 1, n[1] as u64 + 1);
            node_ijk = keys.iter().map(|k| [(k % sx) as u32, ((k / sx) % sy) as u32, (k / (sx * sy)) as u32]).collect();
            index = Index::Hash(keys.iter().enumerate().map(|(i, k)| (*k, i as u32)).collect());
        }
        let mut cell_nodes = vec![[0u32; 8]; cell_ijk.len()];
        let mut node_cells = vec![[NONE; 8]; node_ijk.len()];
        for (ci, c) in cell_ijk.iter().enumerate() {
            for q in 0..8 {
                let nq = index.get(Topo::node_key(&n, corner(*c, q)));
                cell_nodes[ci][q] = nq;
                // Seen from that node, this cell sits at offset 7 - q.
                node_cells[nq as usize][7 - q] = ci as u32;
            }
        }
        Topo { n, cell_ijk, cell_nodes, node_ijk, node_cells }
    }

    pub fn node_index(&self) -> Index {
        let keys: Vec<u64> = self.node_ijk.iter().map(|q| Topo::node_key(&self.n, *q)).collect();
        Index::new(&keys, (self.n[0] as u64 + 1) * (self.n[1] as u64 + 1) * (self.n[2] as u64 + 1))
    }

    pub fn cell_index(&self) -> Index {
        let keys: Vec<u64> = self.cell_ijk.iter().map(|q| Topo::cell_key(&self.n, *q)).collect();
        Index::new(&keys, self.n[0] as u64 * self.n[1] as u64 * self.n[2] as u64)
    }

    pub fn bytes(&self) -> usize {
        self.cell_ijk.len() * 44 + self.node_ijk.len() * 44
    }
}

pub struct Level {
    pub topo: Topo,
    /// Per cell: pool index.
    pub elem: Vec<u32>,
    /// Per cell: factor on the pool matrix.
    pub scale: Vec<f32>,
    /// 576 numbers per matrix.
    pub pool: Vec<f64>,
    /// Per node: bit c set = dof c held (given, or no stiffness).
    pub fixed: Vec<u8>,
    /// Per dof: 1 / diagonal, 0 where held.
    pub dinv: Vec<f64>,
    /// True when the matrices are plain element matrices, for which moving
    /// the whole body costs no force (not so on coarse levels, where held
    /// dofs are folded in). Rows are then formed from movements relative to
    /// the row's node, which keeps reactions exact for large rigid shifts.
    pub rigid: bool,
    /// Per node: 1 = all 8 cells share one matrix and scale; use the stencil.
    kind: Vec<u8>,
    stencil_of: Vec<u32>,
    /// 3 rows x 81 per stencil.
    stencils: Vec<f64>,
    /// For each of the 27 neighbours: a cell offset d and local node q that reach it.
    reach: [(u8, u8); 27],
}

impl Level {
    pub fn nodes(&self) -> usize {
        self.topo.node_ijk.len()
    }
    pub fn dofs(&self) -> usize {
        3 * self.nodes()
    }
    pub fn free_dofs(&self) -> usize {
        self.dinv.iter().filter(|d| **d != 0.0).count()
    }
    pub fn solid_cells(&self) -> usize {
        self.elem.len()
    }

    /// From a dense box: `elem` per box cell (`VOID` = none), `fixed` per box node.
    pub fn new(n: [usize; 3], elem: Vec<u32>, scale: Vec<f32>, pool: Vec<f64>, fixed: Vec<u8>) -> Level {
        let mut cells = Vec::new();
        let (mut e2, mut s2) = (Vec::new(), Vec::new());
        for (c, e) in elem.iter().enumerate() {
            if *e != VOID {
                cells.push([(c % n[0]) as u32, ((c / n[0]) % n[1]) as u32, (c / (n[0] * n[1])) as u32]);
                e2.push(*e);
                s2.push(scale[c]);
            }
        }
        let topo = Topo::new(n, cells);
        let f2 = topo.node_ijk.iter().map(|q| fixed[Topo::node_key(&n, *q) as usize]).collect();
        Level::build(topo, e2, s2, pool, f2)
    }

    /// `fixed` per stored node: the given constraints. Dofs without stiffness are added.
    pub fn build(topo: Topo, elem: Vec<u32>, scale: Vec<f32>, pool: Vec<f64>, mut fixed: Vec<u8>) -> Level {
        let mut reach = [(0u8, 0u8); 27];
        let mut cellq = [[0u8; 8]; 8];
        for d in 0..8 {
            for q in 0..8 {
                let p = [0, 1, 2].map(|a| (d >> a & 1) + (q >> a & 1));
                let m = p[0] + 3 * p[1] + 9 * p[2];
                cellq[d][q] = m as u8;
                reach[m] = (d as u8, q as u8);
            }
        }
        let nodes = topo.node_ijk.len();
        assert_eq!(fixed.len(), nodes);
        assert_eq!(elem.len(), topo.cell_ijk.len());
        let mut used = vec![0u32; pool.len() / 576];
        for e in &elem {
            used[*e as usize] += 1;
        }
        let dinv = Level::diagonal(&topo, &elem, &scale, &pool, &mut fixed);
        // Stencils for matrices that fill whole regions.
        let mut stencil_of = vec![NONE; used.len()];
        let mut stencils = Vec::new();
        for (e, &cnt) in used.iter().enumerate() {
            if cnt < STENCIL_MIN_USE {
                continue;
            }
            stencil_of[e] = (stencils.len() / 243) as u32;
            let ke = &pool[e * 576..][..576];
            let mut st = [0.0f64; 243];
            for d in 0..8 {
                let l = 7 - d;
                for q in 0..8 {
                    let m = cellq[d][q] as usize;
                    for a in 0..3 {
                        for b in 0..3 {
                            st[a * 81 + 3 * m + b] += ke[(3 * l + a) * 24 + 3 * q + b];
                        }
                    }
                }
            }
            stencils.extend_from_slice(&st);
        }
        let mut kind = vec![0u8; nodes];
        for (nq, cells) in topo.node_cells.iter().enumerate() {
            if cells.iter().any(|c| *c == NONE) {
                continue;
            }
            let c0 = cells[0] as usize;
            if stencil_of[elem[c0] as usize] == NONE {
                continue;
            }
            if cells.iter().all(|c| elem[*c as usize] == elem[c0] && scale[*c as usize] == scale[c0]) {
                kind[nq] = 1;
            }
        }
        Level { topo, elem, scale, pool, fixed, dinv, rigid: false, kind, stencil_of, stencils, reach }
    }

    /// 1 / diagonal per dof (0 where held); dofs without stiffness join `fixed`.
    fn diagonal(topo: &Topo, elem: &[u32], scale: &[f32], pool: &[f64], fixed: &mut [u8]) -> Vec<f64> {
        let nodes = topo.node_ijk.len();
        // By scattering (set-up only, serial, fixed order).
        let mut diag = vec![0.0f64; 3 * nodes];
        for c in 0..elem.len() {
            let s = scale[c] as f64;
            let ke = &pool[elem[c] as usize * 576..][..576];
            for (q, nq) in topo.cell_nodes[c].into_iter().enumerate() {
                for a in 0..3 {
                    diag[3 * nq as usize + a] += s * ke[(3 * q + a) * 25];
                }
            }
        }
        let mut dinv = vec![0.0f64; 3 * nodes];
        for nq in 0..nodes {
            for a in 0..3 {
                let d = diag[3 * nq + a];
                if d > 0.0 && fixed[nq] >> a & 1 == 0 {
                    dinv[3 * nq + a] = 1.0 / d;
                } else {
                    fixed[nq] |= 1 << a;
                }
            }
        }
        dinv
    }

    /// Replaces the multiplier of every cell's matrix (the same cells, matrices and held dofs).
    pub fn set_scale(&mut self, scale: Vec<f32>) {
        assert_eq!(scale.len(), self.elem.len());
        self.scale = scale;
        let mut fixed = std::mem::take(&mut self.fixed);
        self.dinv = Level::diagonal(&self.topo, &self.elem, &self.scale, &self.pool, &mut fixed);
        self.fixed = fixed;
        for (nq, cells) in self.topo.node_cells.iter().enumerate() {
            self.kind[nq] = 0;
            if cells.iter().any(|c| *c == NONE) {
                continue;
            }
            let c0 = cells[0] as usize;
            if self.stencil_of[self.elem[c0] as usize] == NONE {
                continue;
            }
            if cells.iter().all(|c| self.elem[*c as usize] == self.elem[c0] && self.scale[*c as usize] == self.scale[c0]) {
                self.kind[nq] = 1;
            }
        }
    }

    /// Replaces the held dofs (the same cells and matrices).
    pub fn set_fixed(&mut self, mut fixed: Vec<u8>) {
        assert_eq!(fixed.len(), self.nodes());
        self.dinv = Level::diagonal(&self.topo, &self.elem, &self.scale, &self.pool, &mut fixed);
        self.fixed = fixed;
    }

    /// y = K x on free dofs, 0 on held ones. `x` must be 0 on held dofs.
    pub fn apply(&self, x: &[f64], y: &mut [f64], par: &Par) {
        par.chunks(y, 3 * CHUNK, |ck, out| {
            let n0 = ck * CHUNK;
            for (q, yo) in out.chunks_exact_mut(3).enumerate() {
                self.row(x, n0 + q, yo, true);
            }
        });
    }

    /// y = K x on every dof, held ones included: the force the body needs at
    /// each node to sit at `x`. Reactions are read from it.
    pub fn apply_unmasked(&self, x: &[f64], y: &mut [f64], par: &Par) {
        par.chunks(y, 3 * CHUNK, |ck, out| {
            let n0 = ck * CHUNK;
            for (q, yo) in out.chunks_exact_mut(3).enumerate() {
                self.row(x, n0 + q, yo, false);
            }
        });
    }

    #[inline]
    fn row(&self, x: &[f64], n: usize, yo: &mut [f64], masked: bool) {
        let fx = if masked { self.fixed[n] } else { 0 };
        if fx == 7 {
            yo.fill(0.0);
            return;
        }
        let cells = &self.topo.node_cells[n];
        let xc = if self.rigid { [x[3 * n], x[3 * n + 1], x[3 * n + 2]] } else { [0.0; 3] };
        let mut acc = [0.0f64; 3];
        if self.kind[n] == 1 {
            let mut loc = [0.0f64; 81];
            for (m, (d, q)) in self.reach.iter().enumerate() {
                let nq = 3 * self.topo.cell_nodes[cells[*d as usize] as usize][*q as usize] as usize;
                // Relative to this node: a shift of the whole body then gives
                // exactly no force, whatever the rounding of the stencil.
                loc[3 * m] = x[nq] - xc[0];
                loc[3 * m + 1] = x[nq + 1] - xc[1];
                loc[3 * m + 2] = x[nq + 2] - xc[2];
            }
            let c = cells[0] as usize;
            let st = &self.stencils[self.stencil_of[self.elem[c] as usize] as usize * 243..][..243];
            let s = self.scale[c] as f64;
            for a in 0..3 {
                acc[a] = s * dot_seq(&st[a * 81..a * 81 + 81], &loc);
            }
        } else {
            let mut u = [0.0f64; 24];
            for (d, &c) in cells.iter().enumerate() {
                if c == NONE {
                    continue;
                }
                let c = c as usize;
                for (q, nq) in self.topo.cell_nodes[c].iter().enumerate() {
                    let m = 3 * *nq as usize;
                    u[3 * q] = x[m] - xc[0];
                    u[3 * q + 1] = x[m + 1] - xc[1];
                    u[3 * q + 2] = x[m + 2] - xc[2];
                }
                let s = self.scale[c] as f64;
                let l = 7 - d;
                let ke = &self.pool[self.elem[c] as usize * 576 + 3 * l * 24..][..72];
                for a in 0..3 {
                    acc[a] += s * dot_seq(&ke[a * 24..a * 24 + 24], &u);
                }
            }
        }
        for a in 0..3 {
            yo[a] = if fx >> a & 1 == 1 { 0.0 } else { acc[a] };
        }
    }

    /// Bytes held by this level.
    pub fn bytes(&self) -> usize {
        self.topo.bytes()
            + self.elem.len() * 8
            + self.pool.len() * 8
            + self.fixed.len()
            + self.dinv.len() * 8
            + self.kind.len()
            + self.stencil_of.len() * 4
            + self.stencils.len() * 8
    }

    /// Dense matrix over the free dofs (tests and the coarsest level).
    pub fn dense(&self) -> (Vec<u32>, Vec<f64>) {
        let mut index = vec![NONE; self.dofs()];
        let mut free = Vec::new();
        for d in 0..self.dofs() {
            if self.dinv[d] != 0.0 {
                index[d] = free.len() as u32;
                free.push(d as u32);
            }
        }
        let m = free.len();
        let mut a = vec![0.0f64; m * m];
        for c in 0..self.elem.len() {
            let s = self.scale[c] as f64;
            let ke = &self.pool[self.elem[c] as usize * 576..][..576];
            let nodes = &self.topo.cell_nodes[c];
            for p in 0..24 {
                let gp = index[3 * nodes[p / 3] as usize + p % 3];
                if gp == NONE {
                    continue;
                }
                for q in 0..24 {
                    let gq = index[3 * nodes[q / 3] as usize + q % 3];
                    if gq != NONE {
                        a[gp as usize * m + gq as usize] += s * ke[p * 24 + q];
                    }
                }
            }
        }
        (free, a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::element::{element, Formulation};
    use crate::material::isotropic;

    fn pseudo(i: usize) -> f64 {
        ((i.wrapping_mul(2654435761) >> 7) % 1000) as f64 / 500.0 - 1.0
    }

    /// The gathered operator, with and without stencils, equals the dense one.
    #[test]
    fn apply_matches_dense() {
        let n = [6, 5, 7];
        let cells = n[0] * n[1] * n[2];
        let ke = element(&isotropic(1000.0, 0.3), 1.0, Formulation::IncompatibleModes).k;
        let mut w = [0.0; crate::element::NSUB];
        w[..32].fill(1.0);
        let half = crate::element::Kit::new(&isotropic(1000.0, 0.3), 1.0, Formulation::Plain).build(&w).k;
        let mut pool = ke.clone();
        pool.extend_from_slice(&half);
        let mut elem = vec![0u32; cells];
        let mut scale = vec![1.0f32; cells];
        for c in 0..cells {
            if c % 11 == 3 {
                elem[c] = VOID;
            } else if c % 13 == 5 {
                elem[c] = 1;
            } else if c % 17 == 2 {
                scale[c] = 0.25;
            }
        }
        // A solid stretch so that stencil nodes exist.
        for c in 0..cells {
            if (c / (n[0] * n[1])) >= 4 {
                elem[c] = 0;
                scale[c] = 1.0;
            }
        }
        let nodes = 7 * 6 * 8;
        let mut fixed = vec![0u8; nodes];
        for (q, f) in fixed.iter_mut().enumerate() {
            if q % 7 == 0 {
                *f = 7;
            } else if q % 19 == 4 {
                *f = 2;
            }
        }
        let lv = Level::new(n, elem, scale, pool, fixed);
        assert!(lv.kind.iter().any(|k| *k == 1));
        let (free, a) = lv.dense();
        let m = free.len();
        let mut x = vec![0.0; lv.dofs()];
        for (r, d) in free.iter().enumerate() {
            x[*d as usize] = pseudo(r);
        }
        let mut y = vec![0.0; lv.dofs()];
        lv.apply(&x, &mut y, &Par::new(3));
        let mut worst = 0.0f64;
        for r in 0..m {
            let mut s = 0.0;
            for q in 0..m {
                s += a[r * m + q] * x[free[q] as usize];
            }
            worst = worst.max((s - y[free[r] as usize]).abs());
        }
        assert!(worst < 1e-9, "{worst}");
        for d in 0..lv.dofs() {
            if lv.dinv[d] == 0.0 {
                assert_eq!(y[d], 0.0);
            }
        }
    }
}
