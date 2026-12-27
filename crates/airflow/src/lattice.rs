//! The flow field: a box of cells with a one-cell halo, two copies of the 19
//! populations, and one fused pull-stream-collide step.
//!
//! Each cell's new state depends only on the old field, and rows are written
//! by exactly one thread, so results are bit-identical for any thread count.
use crate::collide::{equilibrium, Collision, C, OPP, Q, W};
use crate::par::{hash_bytes, Par, Ptr, PtrMut, HASH0};
use crate::real::Real;
use crate::tiny;

/// A population smaller than this in size is stored as zero, on every
/// path. Populations are differences from the rest weights (0.03 to 0.3).
/// In the units of a solve: air moves about 0.05 to 0.1 of a cell per
/// step, so one cell per step stands for 1 to 1000 m/s, and 1e-20 for a
/// speed below 1e-16 m/s, a pressure below 1e-14 Pa, or the push of air
/// some 1e-12 K warmer than the rest. Lost in every one of a million
/// steps, all 19 together would change a velocity by 2e-13 of a cell per
/// step at most, less than a ten-thousandth of the 4e-9 that a velocity of
/// 0.05 is rounded to in 32 bits. The bound keeps numbers near the lower
/// end of the 32-bit range (1e-38), where processors and graphics
/// processors may round differently, out of the stored state.
pub const STORED_LEAST: f64 = 1e-20;

#[inline(always)]
fn drop_tiny<R: Real>(h: &mut [R; Q]) {
    let least = R::of(STORED_LEAST);
    for v in h.iter_mut() {
        if *v < least && *v > -least {
            *v = R::ZERO;
        }
    }
}

/// `kind` values. Anything else is `1 + index` into `bcells`.
pub const FLUID: u32 = 0;
pub const SOLID: u32 = u32::MAX;
pub const GHOST: u32 = u32::MAX - 1;

/// Link states of a boundary cell.
pub const L_FLUID: u8 = 0;
pub const L_WALL: u8 = 1;
/// `L_BC + k` is open boundary `k` of `Lattice::bcs`.
pub const L_BC: u8 = 2;

/// An open boundary's state. Values are in lattice units and may be changed
/// between steps (ramps, fans).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bc {
    /// Fixed velocity (inlet, moving wall, far field). It feeds mass at
    /// rest density, so an inlet's rate is exact at ambient density.
    Velocity([f64; 3]),
    /// Fixed density difference from rest (pressure = drho / 3).
    Pressure(f64),
}

/// A fluid cell with at least one link that is not plain fluid.
#[derive(Clone, Debug)]
pub struct BCell {
    pub cell: u32,
    /// Per outgoing direction: `L_FLUID`, `L_WALL` or `L_BC + k`.
    pub link: [u8; Q],
    /// Wall distance along the link, as a fraction of the link (0..1].
    pub q: [f32; Q],
    /// Bodies this cell's wall links end on (0 = unused entry); a fifth
    /// body met by one cell shares the last entry.
    pub bodies: [u16; 4],
    /// Per direction: which entry of `bodies` the link ends on.
    pub owner: [u8; Q],
    /// Where this cell's entries start in `Lattice::bforce`.
    pub fslot: u32,
    /// Added to the relaxation time (sponge zone).
    pub sponge: f32,
    /// One of the six axis links ends on a wall: the wall law sets this
    /// cell's viscosity (`collide::tau_cell`).
    pub wall: bool,
}

pub struct Lattice<R: Real> {
    /// Interior cells per axis.
    pub n: [usize; 3],
    /// Cells per axis with the halo: `n + 2`.
    pub s: [usize; 3],
    pub off: [isize; Q],
    pub(crate) f: Vec<R>,
    pub(crate) g: Vec<R>,
    pub kind: Vec<u32>,
    pub bcells: Vec<BCell>,
    pub bcs: Vec<Bc>,
    /// (ghost cell, the cell it mirrors) for periodic axes, in copy order.
    pub ghosts: Vec<(u32, u32)>,
    /// Interpolated bounce-back on walls (else half-way).
    pub bouzidi: bool,
    /// Interpolated bounce-back alone loses or gains a little mass at every
    /// wall link; with this on, the difference is put back into the rest
    /// population of the same cell, so mass is conserved exactly.
    pub mass_fix: bool,
    /// Cells at walls take their viscosity from the wall law.
    pub wall_law: bool,
    /// Per cell, what the eddy viscosity's length scale squared is
    /// multiplied by (`set_mixing`). Empty: one everywhere.
    pub mix: Vec<f32>,
    pub periodic: [bool; 3],
    /// Uniform body force density.
    pub gforce: [f64; 3],
    /// Per-cell body force density; empty for none.
    pub force: Vec<[R; 3]>,
    /// Velocity of every cell as of the last step; empty unless `store_u`.
    pub u: Vec<[f32; 3]>,
    /// Relaxation time used in every cell in the last step (with the eddy
    /// viscosity); empty unless `store_tau`.
    pub tau_out: Vec<f32>,
    /// Momentum given to walls in the last step: for boundary cell `e`,
    /// entry `e.fslot + k` is what went to body `e.bodies[k]`.
    pub bforce: Vec<[f32; 3]>,
    pub steps: u64,
    /// Tests only: the processor's step keeps numbers below the 32-bit
    /// range's lower end as they are (the usual mode of a processor).
    #[doc(hidden)]
    pub keep_tiny: bool,
}

impl<R: Real> Lattice<R> {
    #[inline]
    pub fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        x + self.s[0] * (y + self.s[1] * z)
    }

    /// Index of interior cell (i, j, k), counted from 0.
    #[inline]
    pub fn cell(&self, i: usize, j: usize, k: usize) -> usize {
        self.idx(i + 1, j + 1, k + 1)
    }

    /// Interior coordinates of a cell index (may be -1 or n for halo cells).
    pub fn ijk(&self, c: usize) -> [i64; 3] {
        let x = c % self.s[0];
        let y = (c / self.s[0]) % self.s[1];
        let z = c / (self.s[0] * self.s[1]);
        [x as i64 - 1, y as i64 - 1, z as i64 - 1]
    }

    pub fn cells(&self) -> usize {
        self.s[0] * self.s[1] * self.s[2]
    }

    pub fn is_fluid(&self, c: usize) -> bool {
        self.kind[c] < GHOST
    }

    pub fn fluid_cells(&self) -> usize {
        self.kind.iter().filter(|k| **k < GHOST).count()
    }

    /// Bytes held per cell of the box.
    pub fn bytes_per_cell(&self) -> f64 {
        let n = self.cells() as f64;
        let b = (self.f.len() + self.g.len()) * R::BYTES
            + self.kind.len() * 4
            + self.force.len() * 3 * R::BYTES
            + self.u.len() * 12
            + self.tau_out.len() * 4
            + self.bcells.len() * std::mem::size_of::<BCell>()
            + self.bforce.len() * 12;
        b as f64 / n
    }

    /// Keeps every cell's velocity in `u` from now on (needed by heat and
    /// cheap probes).
    pub fn store_u(&mut self) {
        if self.u.is_empty() {
            self.u = vec![[0.0; 3]; self.cells()];
            for c in 0..self.cells() {
                if self.is_fluid(c) {
                    let m = self.macro_at(c);
                    self.u[c] = [m[1], m[2], m[3]].map(|v| if v.abs() < STORED_LEAST { 0.0 } else { v as f32 });
                }
            }
        }
    }

    /// Keeps every cell's relaxation time (eddy viscosity) from now on.
    pub fn store_tau(&mut self) {
        if self.tau_out.is_empty() {
            self.tau_out = vec![0.5; self.cells()];
        }
    }

    /// Allocates the per-cell force field (zero).
    pub fn enable_force(&mut self) {
        if self.force.is_empty() {
            self.force = vec![[R::ZERO; 3]; self.cells()];
        }
    }

    /// Sets every fluid cell to equilibrium at `(drho, u)` given per interior
    /// index.
    pub fn init<F: Fn([usize; 3]) -> (f64, [f64; 3])>(&mut self, state: F) {
        for k in 0..self.n[2] {
            for j in 0..self.n[1] {
                for i in 0..self.n[0] {
                    let c = self.cell(i, j, k);
                    if !self.is_fluid(c) {
                        continue;
                    }
                    let (dr, u) = state([i, j, k]);
                    let mut h = equilibrium::<R>(R::of(dr), [R::of(u[0]), R::of(u[1]), R::of(u[2])]);
                    drop_tiny(&mut h);
                    self.f[c * Q..c * Q + Q].copy_from_slice(&h);
                    if !self.u.is_empty() {
                        self.u[c] = [u[0], u[1], u[2]].map(|v| if v.abs() < STORED_LEAST { 0.0 } else { v as f32 });
                    }
                }
            }
        }
    }

    /// `[rho, ux, uy, uz]` of a fluid cell, from the current populations.
    pub fn macro_at(&self, c: usize) -> [f64; 4] {
        let h = &self.f[c * Q..c * Q + Q];
        let mut r = 0.0;
        let mut j = [0.0f64; 3];
        for i in 0..Q {
            let v = h[i].f64();
            r += v;
            j[0] += C[i][0] as f64 * v;
            j[1] += C[i][1] as f64 * v;
            j[2] += C[i][2] as f64 * v;
        }
        let rho = 1.0 + r;
        // Populations are post-collision: they carry the whole force of the
        // step, the velocity only half of it.
        let mut f = self.gforce;
        if !self.force.is_empty() {
            for a in 0..3 {
                f[a] += self.force[c][a].f64();
            }
        }
        [rho, (j[0] - 0.5 * f[0]) / rho, (j[1] - 0.5 * f[1]) / rho, (j[2] - 0.5 * f[2]) / rho]
    }

    /// Whether the link from fluid cell `c` along direction `i` reaches
    /// another fluid cell with no wall or opening in between.
    pub fn link_open(&self, c: usize, i: usize) -> bool {
        let k = self.kind[c];
        if k >= GHOST {
            return false;
        }
        if k != FLUID && self.bcells[k as usize - 1].link[i] != L_FLUID {
            return false;
        }
        let nb = (c as isize + self.off[i]) as usize;
        self.kind[nb] < GHOST
    }

    /// Mass that crosses the listed links in one step, net (lattice units).
    /// Each entry is (cell, direction) of an open link: what leaves along
    /// it minus what comes back. This is the solver's own mass flux, so in
    /// a steady flow it is the same through every section.
    pub fn link_flux(&self, links: &[(u32, u8)]) -> f64 {
        let mut q = 0.0;
        for &(c, i) in links {
            let (c, i) = (c as usize, i as usize);
            let nb = (c as isize + self.off[i]) as usize;
            q += self.f[c * Q + i].f64() - self.f[nb * Q + OPP[i]].f64();
        }
        q
    }

    /// Mass that left the listed fluid cells through their open-boundary
    /// links in the last step, net (lattice units): the cells' loss of
    /// mass minus what crossed their links to other fluid cells. Exact for
    /// cells whose other links end on walls (with `mass_fix`).
    pub fn boundary_outflow(&self, cells: &[u32]) -> f64 {
        if self.steps == 0 {
            return 0.0;
        }
        let mut q = 0.0;
        for &c in cells {
            let c = c as usize;
            let k = self.kind[c];
            if k >= GHOST {
                continue;
            }
            let (mut a, mut b) = (0.0, 0.0);
            for i in 0..Q {
                a += self.g[c * Q + i].f64();
                b += self.f[c * Q + i].f64();
            }
            let mut m = a - b;
            for i in 1..Q {
                if k == FLUID || self.bcells[k as usize - 1].link[i] == L_FLUID {
                    let nb = (c as isize + self.off[i]) as usize;
                    m -= self.g[c * Q + i].f64() - self.g[nb * Q + OPP[i]].f64();
                }
            }
            q += m;
        }
        q
    }

    /// Density difference from rest of a cell (pressure = drho / 3).
    pub fn drho_at(&self, c: usize) -> f64 {
        let mut r = 0.0;
        for v in &self.f[c * Q..c * Q + Q] {
            r += v.f64();
        }
        r
    }

    /// Velocity of a fluid cell.
    pub fn vel_at(&self, c: usize) -> [f64; 3] {
        if !self.u.is_empty() {
            let u = self.u[c];
            return [u[0] as f64, u[1] as f64, u[2] as f64];
        }
        let m = self.macro_at(c);
        [m[1], m[2], m[3]]
    }

    /// Sum of density differences over all fluid cells, in index order.
    pub fn mass(&self) -> f64 {
        let mut s = 0.0;
        for c in 0..self.cells() {
            if self.kind[c] < GHOST {
                s += self.drho_at(c);
            }
        }
        s
    }

    /// Force on a body from the last step (momentum exchange), lattice units.
    /// Body 0 sums every wall.
    pub fn body_force(&self, body: u16) -> [f64; 3] {
        let mut s = [0.0f64; 3];
        for e in &self.bcells {
            for k in 0..4 {
                if e.bodies[k] != 0 && (body == 0 || e.bodies[k] == body) {
                    let f = self.bforce[e.fslot as usize + k];
                    s[0] += f[0] as f64;
                    s[1] += f[1] as f64;
                    s[2] += f[2] as f64;
                }
            }
        }
        s
    }

    /// The populations of every cell, 19 each (differences from the rest weights).
    pub fn populations(&self) -> &[R] {
        &self.f
    }

    /// Fingerprint of the whole field's bits.
    pub fn hash(&self) -> u64 {
        let mut h = HASH0;
        // SAFETY: plain floats (`Real` is f32 or f64: no padding) viewed as
        // the bytes they are made of, for the length of the borrow.
        let bytes = unsafe { std::slice::from_raw_parts(self.f.as_ptr() as *const u8, self.f.len() * R::BYTES) };
        hash_bytes(&mut h, bytes);
        h
    }

    /// True if any population is not finite or the density left (0.5, 2).
    pub fn blown(&self) -> bool {
        let step = (self.cells() / 4096).max(1);
        let mut c = 0;
        while c < self.cells() {
            if self.kind[c] < GHOST {
                let d = self.drho_at(c);
                if !d.is_finite() || d.abs() > 0.5 {
                    return true;
                }
            }
            c += step;
        }
        false
    }

    /// The step writes through raw pointers; the fields it relies on are
    /// public, so their sizes and indices are checked first (the cost is
    /// that of the boundary cells, a small share of a step).
    fn check_buffers(&self) {
        let n = self.cells();
        let ok = self.s == [self.n[0] + 2, self.n[1] + 2, self.n[2] + 2]
            && self.f.len() == n * Q
            && self.g.len() == n * Q
            && self.kind.len() == n
            && (self.u.is_empty() || self.u.len() == n)
            && (self.tau_out.is_empty() || self.tau_out.len() == n)
            && (self.force.is_empty() || self.force.len() == n)
            && (0..Q).all(|i| self.off[i] == C[i][0] as isize + self.s[0] as isize * (C[i][1] as isize + self.s[1] as isize * C[i][2] as isize));
        assert!(ok, "Lattice: a buffer or offset does not match the grid");
        let mut slots = 0usize;
        for (k, e) in self.bcells.iter().enumerate() {
            let c = e.cell as usize;
            let good = c < n && self.kind[c] == k as u32 + 1 && e.fslot as usize == slots && e.owner.iter().all(|o| *o < 4) && e.link.iter().all(|l| *l < L_BC || ((*l - L_BC) as usize) < self.bcs.len());
            assert!(good, "Lattice: boundary cell {k} does not match the grid (buffer)");
            slots += e.bodies.iter().filter(|b| **b != 0).count().max(1);
        }
        assert!(self.bforce.len() == slots, "Lattice: force buffer does not match the boundary cells");
        for &(d, r) in &self.ghosts {
            assert!((d as usize) < n && (r as usize) < n, "Lattice: ghost outside the buffer");
        }
    }

    fn fill_ghosts(&mut self) {
        for (d, r) in &self.ghosts {
            let (d, r) = (*d as usize, *r as usize);
            self.f.copy_within(r * Q..r * Q + Q, d * Q);
        }
    }

    /// One time step with collision model `m`.
    /// Narrow passages in turbulent flow: the grid cannot hold the eddies
    /// that carry momentum across a passage fewer than about 30 cells
    /// wide, and the bulk eddy viscosity (length `cs` cells) is far too
    /// small to stand in for them, so the air in the middle runs too fast
    /// and the walls pull too little. There the length scale becomes
    /// Prandtl's mixing length, `0.41 x` wall distance up to `0.14 x` the
    /// passage's half width. Passages wider than 48 cells and open air
    /// keep `cs`; between 32 and 48 cells the two are blended. Only for
    /// runs known to be turbulent: in laminar flow this would add
    /// viscosity that is not there.
    pub fn set_mixing(&mut self, cs: f64) {
        let n = self.kind.len();
        let off = [self.off[1], self.off[2], self.off[3], self.off[4], self.off[5], self.off[6]];
        let mut d = vec![f32::INFINITY; n];
        let mut queue: Vec<u32> = Vec::new();
        for c in 0..n {
            let k = self.kind[c];
            if k != FLUID && k < GHOST && self.bcells[k as usize - 1].wall {
                d[c] = 0.5;
                queue.push(c as u32);
            }
        }
        let mut head = 0;
        while head < queue.len() {
            let c = queue[head] as usize;
            head += 1;
            for o in off {
                let nb = c as isize + o;
                if nb < 0 || nb as usize >= n {
                    continue;
                }
                let nb = nb as usize;
                if self.kind[nb] < GHOST && d[nb] > d[c] + 1.0 {
                    d[nb] = d[c] + 1.0;
                    queue.push(nb as u32);
                }
            }
        }
        // Half width of the passage a cell lies in: the largest wall
        // distance reached by walking away from the walls.
        let mut r = d.clone();
        for _ in 0..64 {
            let mut changed = false;
            let mut visit = |c: usize, r: &mut Vec<f32>| {
                if !d[c].is_finite() {
                    return;
                }
                for o in off {
                    let nb = c as isize + o;
                    if nb >= 0 && (nb as usize) < n {
                        let nb = nb as usize;
                        if d[nb].is_finite() && d[nb] >= d[c] && r[nb] > r[c] {
                            r[c] = r[nb];
                            changed = true;
                        }
                    }
                }
            };
            for c in 0..n {
                visit(c, &mut r);
            }
            for c in (0..n).rev() {
                visit(c, &mut r);
            }
            if !changed {
                break;
            }
        }
        self.mix = vec![1.0; n];
        for c in 0..n {
            if d[c].is_finite() {
                let w = ((24.0 - r[c] as f64) / 8.0).clamp(0.0, 1.0);
                let l = (0.41 * d[c] as f64).min(0.14 * r[c] as f64).max(cs);
                let l = cs + w * (l - cs);
                self.mix[c] = ((l / cs) * (l / cs)) as f32;
            }
        }
    }

    pub fn step<M: Collision<R>>(&mut self, m: &M, par: &Par) {
        self.step_begin();
        self.step_cells(m, par, false);
        self.step_end();
    }

    /// First part of a step: checks, and the periodic halo.
    pub(crate) fn step_begin(&mut self) {
        self.check_buffers();
        self.fill_ghosts();
    }

    /// Middle part of a step: the new state of every air cell, or with
    /// `boundary_only` of the cells in `bcells` alone (the plain cells are
    /// then written by someone else, see `gpu`), into the second copy.
    /// Call right after `step_begin`, whose checks it rests on.
    #[inline(never)]
    pub(crate) fn step_cells<M: Collision<R>>(&mut self, m: &M, par: &Par, boundary_only: bool) {
        let keep_tiny = self.keep_tiny;
        let s = self.s;
        let rows = s[1] * s[2];
        let off = self.off;
        let src = Ptr(self.f.as_ptr());
        let dst = PtrMut(self.g.as_mut_ptr());
        let kind = Ptr(self.kind.as_ptr());
        let has_force = !self.force.is_empty();
        let force = Ptr(self.force.as_ptr());
        let store_u = !self.u.is_empty();
        let uo = PtrMut(self.u.as_mut_ptr());
        let store_tau = !self.tau_out.is_empty();
        let to = PtrMut(self.tau_out.as_mut_ptr());
        let bf = PtrMut(self.bforce.as_mut_ptr());
        let bcells = &self.bcells;
        let bcs = &self.bcs;
        let bouzidi = self.bouzidi;
        let mass_fix = self.mass_fix;
        let wall_law = self.wall_law;
        let has_mix = self.mix.len() == self.kind.len();
        let mix = Ptr(self.mix.as_ptr());
        let gf = [R::of(self.gforce[0]), R::of(self.gforce[1]), R::of(self.gforce[2])];
        let grab = (rows / (par.threads * 16)).clamp(1, 64);
        let cell = move |c: usize| {
            let (src, dst, kind, force, uo, bf, to, mix) = (src, dst, kind, force, uo, bf, to, mix);
                    // SAFETY: `check_buffers` (in `step_begin`) found every
                    // buffer as long as the grid. Both callers below give
                    // interior cells only (`Builder::build` makes `bcells`
                    // and their `kind` numbers for interior cells alone), so
                    // every neighbour is inside the box. One thread alone
                    // writes cell `c` and its force slots, and nobody
                    // writes what is read (`src`, `kind`, `force`, `mix`).
                    unsafe {
                        let k = *kind.0.add(c);
                        if k >= GHOST {
                            return;
                        }
                        let fo = if has_force {
                            let f = *force.0.add(c);
                            [f[0] + gf[0], f[1] + gf[1], f[2] + gf[2]]
                        } else {
                            gf
                        };
                        let mut h = [R::ZERO; Q];
                        let mut extra = R::ZERO;
                        if k == FLUID {
                            for i in 0..Q {
                                h[i] = *src.0.add((c as isize - off[i]) as usize * Q + i);
                            }
                        } else {
                            let e = bcells.get_unchecked(k as usize - 1);
                            extra = if e.wall && wall_law && e.sponge == 0.0 { R::of(-1.0 - e.sponge as f64) } else { R::of(e.sponge as f64) };
                            let own = std::slice::from_raw_parts(src.0.add(c * Q), Q);
                            // Density and velocity of this cell, for open links.
                            let mut rho = R::ONE;
                            let mut u = [R::ZERO; 3];
                            if e.link.iter().any(|l| *l >= L_BC) {
                                let mut j = [R::ZERO; 3];
                                for i in 0..Q {
                                    rho += own[i];
                                    j[0] += R::of(C[i][0] as f64) * own[i];
                                    j[1] += R::of(C[i][1] as f64) * own[i];
                                    j[2] += R::of(C[i][2] as f64) * own[i];
                                }
                                let half = R::of(0.5);
                                u = [(j[0] - half * fo[0]) / rho, (j[1] - half * fo[1]) / rho, (j[2] - half * fo[2]) / rho];
                            }
                            let mut wf = [[0.0f32; 3]; 4];
                            let mut kept = R::ZERO;
                            h[0] = own[0];
                            for i in 1..Q {
                                let inc = OPP[i];
                                let l = e.link[i];
                                let v = if l == L_FLUID {
                                    *src.0.add((c as isize + off[i]) as usize * Q + inc)
                                } else if l == L_WALL {
                                    let q = e.q[i];
                                    let v = if !bouzidi || q == 0.5 {
                                        own[i]
                                    } else if q < 0.5 {
                                        let far = (c as isize - off[i]) as usize;
                                        // The cell behind must be air this cell can
                                        // reach: not across another wall.
                                        if e.link[inc] == L_FLUID {
                                            let q2 = R::of(2.0 * q as f64);
                                            q2 * own[i] + (R::ONE - q2) * *src.0.add(far * Q + i)
                                        } else {
                                            own[i]
                                        }
                                    } else {
                                        let a = R::of(0.5 / q as f64);
                                        a * own[i] + (R::ONE - a) * own[inc]
                                    };
                                    // Interpolation does not return exactly what was
                                    // sent; the difference stays in the cell.
                                    kept += own[i] - v;
                                    let p = (own[i] + v).f64() as f32;
                                    let wf = &mut wf[e.owner[i] as usize];
                                    wf[0] += C[i][0] as f32 * p;
                                    wf[1] += C[i][1] as f32 * p;
                                    wf[2] += C[i][2] as f32 * p;
                                    v
                                } else {
                                    let w = R::of(W[i]);
                                    match *bcs.get_unchecked((l - L_BC) as usize) {
                                        Bc::Velocity(uw) => {
                                            let cu = C[i][0] as f64 * uw[0] + C[i][1] as f64 * uw[1] + C[i][2] as f64 * uw[2];
                                            own[i] - R::of(6.0) * w * R::of(cu)
                                        }
                                        Bc::Pressure(dr) => {
                                            let cu = R::of(C[i][0] as f64) * u[0] + R::of(C[i][1] as f64) * u[1] + R::of(C[i][2] as f64) * u[2];
                                            let usq = u[0] * u[0] + u[1] * u[1] + u[2] * u[2];
                                            let dr = R::of(dr);
                                            R::of(2.0) * w * (dr + (R::ONE + dr) * (R::of(4.5) * cu * cu - R::of(1.5) * usq)) - own[i]
                                        }
                                    }
                                };
                                h[inc] = v;
                            }
                            if mass_fix {
                                h[0] += kept;
                            }
                            let slots = e.bodies.iter().filter(|b| **b != 0).count().max(1);
                            for k in 0..slots {
                                *bf.0.add(e.fslot as usize + k) = wf[k];
                            }
                        }
                        let out = if has_mix { m.gain(R::of(*mix.0.add(c) as f64)).collide(&mut h, fo, extra) } else { m.collide(&mut h, fo, extra) };
                        drop_tiny(&mut h);
                        std::ptr::copy_nonoverlapping(h.as_ptr(), dst.0.add(c * Q), Q);
                        if store_u {
                            *uo.0.add(c) = [out[1].f64() as f32, out[2].f64() as f32, out[3].f64() as f32];
                        }
                        if store_tau {
                            *to.0.add(c) = out[4].f64() as f32;
                        }
                    }
        };
        if boundary_only {
            let grab = (bcells.len() / (par.threads * 16)).clamp(1, 4096);
            par.for_ranges(bcells.len(), grab, |a, b| {
                tiny::within(!keep_tiny, || {
                    for e in &bcells[a..b] {
                        cell(e.cell as usize);
                    }
                })
            });
            return;
        }
        par.for_ranges(rows, grab, |r0, r1| {
            tiny::within(!keep_tiny, || {
                for row in r0..r1 {
                    let (y, z) = (row % s[1], row / s[1]);
                    if y == 0 || y == s[1] - 1 || z == 0 || z == s[2] - 1 {
                        continue;
                    }
                    let base = row * s[0];
                    for x in 1..s[0] - 1 {
                        cell(base + x);
                    }
                }
            })
        });
    }

    /// Last part of a step: the second copy becomes the field.
    pub(crate) fn step_end(&mut self) {
        let (store_u, store_tau) = (!self.u.is_empty(), !self.tau_out.is_empty());
        std::mem::swap(&mut self.f, &mut self.g);
        if store_u {
            for (d, r) in &self.ghosts {
                self.u[*d as usize] = self.u[*r as usize];
            }
        }
        if store_tau {
            for (d, r) in &self.ghosts {
                self.tau_out[*d as usize] = self.tau_out[*r as usize];
            }
        }
        self.steps += 1;
    }
}
