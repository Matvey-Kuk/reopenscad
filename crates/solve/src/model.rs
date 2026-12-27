//! A structural problem on a grid: cells with materials, held dofs, loads.
use std::collections::HashMap;
use std::time::Instant;

use crate::element::{sub, Formulation, Kit, NSUB, SUB};
use crate::grid::Grid;
use crate::material::C6;
use crate::multigrid::{Mg, MgOpts};
use crate::operator::{Level, VOID};
use crate::par::Par;
use crate::pcg::{pcg, Jacobi};

/// How a cell cut by the body's surface is treated.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Boundary {
    /// In or out by the cell centre.
    Staircase,
    /// Whole-cell stiffness times the filled share.
    Fill,
    /// Stiffness integrated over the octants that are at least half filled.
    Octants,
    /// Stiffness integrated over the octants, each weighted by its filled share.
    OctantFill,
    /// Stiffness integrated over the 4 x 4 x 4 sub-cells whose centre is inside.
    Sub,
    /// Stiffness integrated over the 4 x 4 x 4 sub-cells, each weighted by its filled share.
    SubFill,
}

pub const BOUNDARIES: [Boundary; 6] =
    [Boundary::Staircase, Boundary::Fill, Boundary::Octants, Boundary::OctantFill, Boundary::Sub, Boundary::SubFill];

impl Boundary {
    pub fn name(self) -> &'static str {
        match self {
            Boundary::Staircase => "staircase",
            Boundary::Fill => "fill share",
            Boundary::Octants => "octants",
            Boundary::OctantFill => "octants x share",
            Boundary::Sub => "sub-cells",
            Boundary::SubFill => "sub-cells x share",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Precond {
    Jacobi,
    Mg(MgOpts),
}

#[derive(Clone, Copy, Debug)]
pub struct SolveOpts {
    pub precond: Precond,
    /// Relative residual.
    pub tol: f64,
    pub max_iter: usize,
    pub threads: usize,
}

impl Default for SolveOpts {
    fn default() -> Self {
        SolveOpts { precond: Precond::Mg(MgOpts::default()), tol: 1e-6, max_iter: 500, threads: Par::all().threads }
    }
}

pub struct Solution {
    /// 3 per node.
    pub u: Vec<f64>,
    pub iters: usize,
    pub rel_res: f64,
    pub converged: bool,
    pub breakdown: bool,
    /// The coarsest multigrid matrix was singular (body not held, or an
    /// element with zero-energy modes). The result is not to be trusted.
    pub singular: bool,
    /// Level set-up (operators, coarse levels, eigenvalues), seconds.
    pub setup_s: f64,
    pub solve_s: f64,
    /// Solver memory: levels, work vectors, the five CG vectors.
    pub bytes: usize,
    pub levels: usize,
    pub free_dofs: usize,
    pub solid_cells: usize,
    /// Distinct element matrices on the fine level (one per material and cut pattern).
    pub matrices: usize,
}

pub struct Model {
    pub grid: Grid,
    pub form: Formulation,
    pub mats: Vec<C6>,
    /// Per cell: element matrix in `pool`, or `VOID`.
    pub elem: Vec<u32>,
    /// Per cell: stiffness factor.
    pub scale: Vec<f32>,
    /// Per cell: filled share of the volume (for body forces and averages).
    pub fill: Vec<f32>,
    /// Per cell: material index.
    pub mat: Vec<u16>,
    pub pool: Vec<f64>,
    /// 216 per pool matrix (zeros when the formulation has no internal modes).
    pub recover: Vec<f64>,
    /// 54 per pool matrix: mean of the internal strain modes (zeros without them).
    pub gmean: Vec<f64>,
    keys: HashMap<(u16, u8, [u8; NSUB]), u32>,
    kits: Vec<Kit>,
    /// Per node: bit c = dof c held.
    pub fixed: Vec<u8>,
    /// Nodal forces, 3 per node.
    pub f: Vec<f64>,
}

impl Model {
    pub fn new(grid: Grid, form: Formulation) -> Model {
        let (c, n) = (grid.cells(), grid.nodes());
        Model {
            grid,
            form,
            mats: Vec::new(),
            elem: vec![VOID; c],
            scale: vec![0.0; c],
            fill: vec![0.0; c],
            mat: vec![0; c],
            pool: Vec::new(),
            recover: Vec::new(),
            gmean: Vec::new(),
            keys: HashMap::new(),
            kits: Vec::new(),
            fixed: vec![0; n],
            f: vec![0.0; 3 * n],
        }
    }

    pub fn material(&mut self, c: C6) -> u16 {
        self.mats.push(c);
        self.kits.push(Kit::new(&c, self.grid.h, self.form));
        (self.mats.len() - 1) as u16
    }

    /// Pool index of the element of a material whose sub-cell s is filled
    /// to `count[s] / den`.
    pub fn element_id(&mut self, mat: u16, count: &[u8; NSUB], den: u8) -> u32 {
        let key = (mat, den, *count);
        if let Some(id) = self.keys.get(&key) {
            return *id;
        }
        let w = count.map(|n| n as f64 / den as f64);
        let e = self.kits[mat as usize].build(&w);
        let id = (self.pool.len() / 576) as u32;
        self.pool.extend_from_slice(&e.k);
        if e.recover.is_empty() {
            self.recover.extend(std::iter::repeat(0.0).take(216));
        } else {
            self.recover.extend_from_slice(&e.recover);
        }
        if e.gmean.is_empty() {
            self.gmean.extend(std::iter::repeat(0.0).take(54));
        } else {
            self.gmean.extend_from_slice(&e.gmean);
        }
        self.keys.insert(key, id);
        id
    }

    pub fn set(&mut self, cell: usize, mat: u16, count: &[u8; NSUB], den: u8, scale: f64, fill: f64) {
        self.elem[cell] = self.element_id(mat, count, den);
        self.scale[cell] = scale as f32;
        self.fill[cell] = fill as f32;
        self.mat[cell] = mat;
    }

    /// A full cell; `scale` multiplies its stiffness (1 for plain solid).
    pub fn solid(&mut self, cell: usize, mat: u16, scale: f64) {
        self.set(cell, mat, &[1; NSUB], 1, scale, 1.0);
    }

    /// Fills the cells of a body given by `inside`. Filled shares come from
    /// 4^3 sample points per cell (8^3 in cut cells for `SubFill`).
    pub fn fill_implicit(&mut self, mat: u16, inside: &dyn Fn([f64; 3]) -> bool, bnd: Boundary) {
        let g = self.grid;
        for c in 0..g.cells() {
            let q = g.cell_ijk(c);
            let at = |t: [f64; 3]| [0, 1, 2].map(|a| g.origin[a] + (q[a] as f64 + t[a]) * g.h);
            let mut count = [0u8; NSUB];
            let mut total = 0u32;
            for s in 0..NSUB {
                let t = [s % SUB, (s / SUB) % SUB, s / (SUB * SUB)].map(|x| (x as f64 + 0.5) / SUB as f64);
                if inside(at(t)) {
                    count[s] = 1;
                    total += 1;
                }
            }
            let mut fill = total as f64 / NSUB as f64;
            match bnd {
                Boundary::Staircase => {
                    if inside(g.cell_centre(c)) {
                        self.solid(c, mat, 1.0);
                    }
                }
                Boundary::Fill => {
                    if total > 0 {
                        self.set(c, mat, &[1; NSUB], 1, fill, fill);
                    }
                }
                Boundary::Octants | Boundary::OctantFill => {
                    let mut oct = [0u8; 8];
                    for s in 0..NSUB {
                        let o = (s % SUB) / 2 + 2 * (((s / SUB) % SUB) / 2) + 4 * ((s / (SUB * SUB)) / 2);
                        oct[o] += count[s];
                    }
                    let mut w = [0u8; NSUB];
                    for s in 0..NSUB {
                        let o = (s % SUB) / 2 + 2 * (((s / SUB) % SUB) / 2) + 4 * ((s / (SUB * SUB)) / 2);
                        w[s] = if bnd == Boundary::OctantFill { oct[o] } else { 8 * (oct[o] >= 4) as u8 };
                    }
                    if w.iter().any(|x| *x > 0) {
                        self.set(c, mat, &w, 8, 1.0, fill);
                    }
                }
                Boundary::Sub => {
                    if total > 0 {
                        self.set(c, mat, &count, 1, 1.0, fill);
                    }
                }
                Boundary::SubFill => {
                    if total == NSUB as u32 {
                        self.solid(c, mat, 1.0);
                        continue;
                    }
                    // Cut, or empty at the coarse samples: look twice as fine.
                    let mut w = [0u8; NSUB];
                    let mut fine = 0u32;
                    let f = 2 * SUB;
                    for z in 0..f {
                        for y in 0..f {
                            for x in 0..f {
                                let t = [x, y, z].map(|v| (v as f64 + 0.5) / f as f64);
                                if inside(at(t)) {
                                    w[sub(x / 2, y / 2, z / 2)] += 1;
                                    fine += 1;
                                }
                            }
                        }
                    }
                    if fine > 0 {
                        fill = fine as f64 / (f * f * f) as f64;
                        self.set(c, mat, &w, 8, 1.0, fill);
                    }
                }
            }
        }
    }

    /// Gives every void cell that touches the body a full-cell stiffness of
    /// `scale` (a "fictitious domain" film). Stops cut cells that hang on by
    /// an edge or a corner from turning freely. Carries no load.
    pub fn ghost(&mut self, mat: u16, scale: f64) -> usize {
        let active = self.active();
        let mut added = 0;
        for c in 0..self.grid.cells() {
            if self.elem[c] == VOID && self.grid.cell_nodes(c).iter().any(|n| active[*n]) {
                self.solid(c, mat, scale);
                self.fill[c] = 0.0;
                added += 1;
            }
        }
        added
    }

    /// Nodes that touch at least one non-void cell.
    pub fn active(&self) -> Vec<bool> {
        let mut a = vec![false; self.grid.nodes()];
        for c in 0..self.grid.cells() {
            if self.elem[c] != VOID {
                for n in self.grid.cell_nodes(c) {
                    a[n] = true;
                }
            }
        }
        a
    }

    /// Holds dofs: `f(position, [i, j, k])` returns the axis bits to hold.
    pub fn fix_where(&mut self, f: impl Fn([f64; 3], [usize; 3]) -> u8) {
        for n in 0..self.grid.nodes() {
            self.fixed[n] |= f(self.grid.node_pos(n), self.grid.node_ijk(n));
        }
    }

    /// Traction `t` (force per area) on the grid's outer face across `axis`,
    /// on every non-void cell there. Returns the loaded area.
    pub fn traction(&mut self, axis: usize, hi: bool, t: [f64; 3]) -> f64 {
        let g = self.grid;
        let layer = if hi { g.n[axis] - 1 } else { 0 };
        let mut area = 0.0;
        for c in 0..g.cells() {
            if self.elem[c] == VOID || g.cell_ijk(c)[axis] != layer {
                continue;
            }
            let a = g.h * g.h * self.fill[c] as f64;
            area += a;
            for (q, n) in g.cell_nodes(c).into_iter().enumerate() {
                if (q >> axis & 1 == 1) == hi {
                    for d in 0..3 {
                        self.f[3 * n + d] += 0.25 * a * t[d];
                    }
                }
            }
        }
        area
    }

    /// Nodal forces of a body force density `b(position)`, sampled at `s`^3
    /// points per non-void cell. `b` must be zero outside the body.
    pub fn body_force(&self, b: &dyn Fn([f64; 3]) -> [f64; 3], s: usize) -> Vec<f64> {
        let g = self.grid;
        let mut f = vec![0.0; 3 * g.nodes()];
        let dv = (g.h / s as f64).powi(3);
        for c in 0..g.cells() {
            if self.elem[c] == VOID {
                continue;
            }
            let [i, j, k] = g.cell_ijk(c);
            let nodes = g.cell_nodes(c);
            for a in 0..s {
                for bb in 0..s {
                    for d in 0..s {
                        let t = [(a as f64 + 0.5) / s as f64, (bb as f64 + 0.5) / s as f64, (d as f64 + 0.5) / s as f64];
                        let p = [
                            g.origin[0] + (i as f64 + t[0]) * g.h,
                            g.origin[1] + (j as f64 + t[1]) * g.h,
                            g.origin[2] + (k as f64 + t[2]) * g.h,
                        ];
                        let bv = b(p);
                        if bv == [0.0; 3] {
                            continue;
                        }
                        for (q, n) in nodes.iter().enumerate() {
                            let mut w = dv;
                            for ax in 0..3 {
                                w *= if q >> ax & 1 == 1 { t[ax] } else { 1.0 - t[ax] };
                            }
                            for ax in 0..3 {
                                f[3 * n + ax] += w * bv[ax];
                            }
                        }
                    }
                }
            }
        }
        f
    }

    /// Adds weight: `rho_g` is force per volume.
    pub fn gravity(&mut self, rho_g: [f64; 3]) {
        let g = self.grid;
        for c in 0..g.cells() {
            if self.elem[c] == VOID {
                continue;
            }
            let w = self.fill[c] as f64 * g.h.powi(3) / 8.0;
            for n in g.cell_nodes(c) {
                for a in 0..3 {
                    self.f[3 * n + a] += w * rho_g[a];
                }
            }
        }
    }

    /// The six rigid motions at a node, about the grid's centre.
    fn rigid(&self, n: usize) -> [[f64; 6]; 3] {
        let g = self.grid;
        let p = g.node_pos(n);
        let x = [0, 1, 2].map(|a| (p[a] - g.origin[a]) / g.h - 0.5 * g.n[a] as f64);
        // Rows: displacement component; columns: 3 shifts, 3 turns (w x r).
        [
            [1.0, 0.0, 0.0, 0.0, x[2], -x[1]],
            [0.0, 1.0, 0.0, -x[2], 0.0, x[0]],
            [0.0, 0.0, 1.0, x[1], -x[0], 0.0],
        ]
    }

    /// Removes the net force and moment of `f` by a rigid-body-shaped body
    /// load, so that a free body is in exact balance.
    pub fn equilibrate(&self, f: &mut [f64]) {
        let g = self.grid;
        let mut w = vec![0.0f64; g.nodes()];
        for c in 0..g.cells() {
            if self.elem[c] != VOID {
                for n in g.cell_nodes(c) {
                    w[n] += self.fill[c] as f64 / 8.0;
                }
            }
        }
        let mut m = [[0.0f64; 7]; 6];
        for n in 0..g.nodes() {
            if w[n] == 0.0 {
                continue;
            }
            let r = self.rigid(n);
            for a in 0..3 {
                for p in 0..6 {
                    m[p][6] += r[a][p] * f[3 * n + a];
                    for q in 0..6 {
                        m[p][q] += w[n] * r[a][p] * r[a][q];
                    }
                }
            }
        }
        for col in 0..6 {
            let mut p = col;
            for r in col + 1..6 {
                if m[r][col].abs() > m[p][col].abs() {
                    p = r;
                }
            }
            m.swap(col, p);
            let d = m[col][col];
            for x in m[col].iter_mut() {
                *x /= d;
            }
            for r in 0..6 {
                if r != col {
                    let fr = m[r][col];
                    for x in 0..7 {
                        m[r][x] -= fr * m[col][x];
                    }
                }
            }
        }
        for n in 0..g.nodes() {
            if w[n] == 0.0 {
                continue;
            }
            let r = self.rigid(n);
            for a in 0..3 {
                for p in 0..6 {
                    f[3 * n + a] -= w[n] * r[a][p] * m[p][6];
                }
            }
        }
    }

    /// Holds six well-spread dofs so that a free body cannot drift. With a
    /// balanced load they carry no force.
    pub fn pin_rigid(&mut self) {
        let active = self.active();
        let mut basis: Vec<[f64; 6]> = Vec::new();
        for _ in 0..6 {
            let mut best = (0.0f64, 0usize, 0usize, [0.0f64; 6]);
            for n in 0..self.grid.nodes() {
                if !active[n] {
                    continue;
                }
                let r = self.rigid(n);
                for a in 0..3 {
                    let mut row = [0.0; 6];
                    for p in 0..6 {
                        row[p] = r[a][p];
                    }
                    for b in &basis {
                        let d: f64 = (0..6).map(|p| b[p] * row[p]).sum();
                        for p in 0..6 {
                            row[p] -= d * b[p];
                        }
                    }
                    let norm: f64 = row.iter().map(|x| x * x).sum();
                    if norm > best.0 {
                        best = (norm, n, a, row);
                    }
                }
            }
            assert!(best.0 > 1e-9, "cannot pin the body");
            let s = best.0.sqrt();
            basis.push(best.3.map(|x| x / s));
            self.fixed[best.1] |= 1 << best.2;
        }
    }

    /// The fine operator.
    pub fn level(&self) -> Level {
        Level::new(self.grid.n, self.elem.clone(), self.scale.clone(), self.pool.clone(), self.fixed.clone())
    }

    pub fn solve(&self, o: &SolveOpts) -> Solution {
        let par = Par::new(o.threads);
        let t0 = Instant::now();
        let lv = self.level();
        // The level stores only nodes that touch a cell: gather, solve, scatter.
        let at: Vec<usize> = lv.topo.node_ijk.iter().map(|q| self.grid.node(q[0] as usize, q[1] as usize, q[2] as usize)).collect();
        let mut b = vec![0.0; lv.dofs()];
        for (m, n) in at.iter().enumerate() {
            for a in 0..3 {
                if lv.dinv[3 * m + a] != 0.0 {
                    b[3 * m + a] = self.f[3 * n + a];
                }
            }
        }
        let mut u = vec![0.0; b.len()];
        let cg_bytes = 6 * 8 * b.len();
        let (st, setup_s, solve_s, bytes, levels, singular) = match o.precond {
            Precond::Jacobi => {
                let setup = t0.elapsed().as_secs_f64();
                let t1 = Instant::now();
                let st = pcg(&lv, &b, &mut u, &mut Jacobi(&lv), o.tol, o.max_iter, &par);
                (st, setup, t1.elapsed().as_secs_f64(), lv.bytes() + cg_bytes, 1, false)
            }
            Precond::Mg(m) => {
                let mut mg = Mg::new(&lv, m, &par);
                let setup = t0.elapsed().as_secs_f64();
                let t1 = Instant::now();
                let st = pcg(&lv, &b, &mut u, &mut mg, o.tol, o.max_iter, &par);
                (st, setup, t1.elapsed().as_secs_f64(), lv.bytes() + mg.bytes() + cg_bytes, mg.levels(), mg.singular())
            }
        };
        let mut full = vec![0.0; self.f.len()];
        for (m, n) in at.iter().enumerate() {
            full[3 * n..3 * n + 3].copy_from_slice(&u[3 * m..3 * m + 3]);
        }
        let u = full;
        Solution {
            u,
            iters: st.iters,
            rel_res: st.rel_res,
            converged: st.converged,
            breakdown: st.breakdown,
            singular,
            setup_s,
            solve_s,
            bytes,
            levels,
            free_dofs: lv.free_dofs(),
            solid_cells: lv.solid_cells(),
            matrices: lv.pool.len() / 576,
        }
    }

    /// Largest displacement length over the nodes.
    pub fn max_displacement(&self, u: &[f64]) -> f64 {
        u.chunks_exact(3).map(|d| (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()).fold(0.0, f64::max)
    }
}
