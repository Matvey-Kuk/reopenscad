//! Heat on the flow grid, one finite-volume discretisation for everything:
//!
//! - air: advection (limited second-order upwind) and diffusion, stepped in
//!   time with the flow, so eddies the flow resolves carry heat and warm air
//!   can drive the flow (Boussinesq);
//! - solids: steady conduction (they would take minutes to warm up in real
//!   time), solved by conjugate gradients against the air temperatures now
//!   next to them, with heat sources in watts and optional radiation;
//! - the two meet through one conductance per face, built from the wall
//!   distance the flow solver already uses, so what leaves a solid is what
//!   enters the air.
use crate::boundary::{TAG_BC, TAG_FLUID};
use crate::lattice::{Lattice, FLUID, GHOST, L_WALL};
use crate::par::{Par, Ptr, PtrMut};
use crate::real::Real;

pub const T_AIR: u8 = 0;
/// Conducting solid: temperature solved by `solve_solids`.
pub const T_SOLID: u8 = 1;
/// Held temperature (an isothermal wall).
pub const T_FIXED: u8 = 2;
/// Open boundary: air entering has the cell's temperature, air leaving
/// takes its own with it; no conduction.
pub const T_OPEN: u8 = 3;
/// No heat passes (default for walls without thermal data).
pub const T_NONE: u8 = 4;

const AXIS_DIRS: [usize; 6] = [1, 2, 3, 4, 5, 6];
pub const STEFAN_BOLTZMANN: f64 = 5.670374e-8;

pub struct Thermal {
    pub s: [usize; 3],
    pub off: [isize; 7],
    pub periodic: [bool; 3],
    /// Temperature per cell, C.
    pub t: Vec<f64>,
    scratch: Vec<f64>,
    pub kind: Vec<u8>,
    /// Conductivity of solid cells, W/(m K).
    pub k: Vec<f32>,
    /// Body tag per cell (as in the builder).
    pub body: Vec<u16>,
    /// Heat released per cell, W.
    pub source: Vec<f32>,
    /// Emissivity per cell for radiation to ambient; empty = no radiation.
    pub emissivity: Vec<f32>,
    pub ambient: f64,
    /// Cell size, m, and time step, s.
    pub dx: f64,
    pub dt: f64,
    /// Air: conductivity W/(m K) and rho x cp J/(m3 K).
    pub k_air: f64,
    pub rho_cp: f64,
    /// Relaxation time of the molecular viscosity (to read the eddy part of
    /// `Lattice::tau_out`) and the turbulent Prandtl number.
    pub tau0: f64,
    pub pr_t: f64,
    /// Heat that entered the air from walls in the last step, W.
    pub wall_heat: f64,
    /// Heat (W, against ambient) carried out through open boundaries in the
    /// last step, net; and the rate at which the air's heat content grew.
    /// In every step `wall_heat + source_heat = open_heat + stored`.
    pub open_heat: f64,
    pub stored: f64,
    /// Heat released directly in air cells, W.
    pub source_heat: f64,
    row_sums: Vec<[f64; 3]>,
    flux: Vec<[f32; 3]>,
}

/// Result of a solid conduction solve.
#[derive(Clone, Copy, Debug, Default)]
pub struct SolidSolve {
    pub cells: usize,
    pub iters: usize,
    pub rel_res: f64,
    /// Largest temperature change against the previous solve, K.
    pub change: f64,
    /// The tolerance was reached.
    pub converged: bool,
    /// Heated cells whose connected solid has no way out for the heat (no
    /// air, no held temperature, no radiation next to it): they have no
    /// steady temperature and are left as they were.
    pub no_path: usize,
    /// One such cell.
    pub no_path_at: usize,
    /// Heat leaving by radiation, W.
    pub radiated: f64,
}

impl SolidSolve {
    /// Whether the temperatures are an answer.
    pub fn ok(&self) -> bool {
        self.converged && self.no_path == 0 && self.rel_res.is_finite()
    }
}

#[inline]
fn limiter(r: f64) -> f64 {
    // van Leer
    if r > 0.0 && r.is_finite() {
        2.0 * r / (1.0 + r)
    } else {
        0.0
    }
}

impl Thermal {
    /// `tag`: the builder's tags, cloned before `build`. Air cells start at
    /// `ambient`; bodies pass no heat until `set_solid` or `set_fixed`.
    pub fn new(tag: &[u16], s: [usize; 3], periodic: [bool; 3], ambient: f64, dx: f64, dt: f64, k_air: f64, rho_cp: f64, tau0: f64) -> Thermal {
        let n = tag.len();
        let mut kind = vec![T_NONE; n];
        for c in 0..n {
            kind[c] = if tag[c] == TAG_FLUID {
                T_AIR
            } else if tag[c] >= TAG_BC {
                T_OPEN
            } else {
                T_NONE
            };
        }
        let off = [0, 1, -1, s[0] as isize, -(s[0] as isize), (s[0] * s[1]) as isize, -((s[0] * s[1]) as isize)];
        // Halo cells never count as air.
        for z in 0..s[2] {
            for y in 0..s[1] {
                for x in 0..s[0] {
                    let p = [x, y, z];
                    if (0..3).any(|a| p[a] == 0 || p[a] == s[a] - 1) {
                        let c = x + s[0] * (y + s[1] * z);
                        if kind[c] == T_AIR {
                            kind[c] = T_NONE;
                        }
                    }
                }
            }
        }
        Thermal {
            s,
            off,
            periodic,
            t: vec![ambient; n],
            scratch: vec![ambient; n],
            kind,
            k: vec![0.0; n],
            body: tag.to_vec(),
            source: vec![0.0; n],
            emissivity: Vec::new(),
            ambient,
            dx,
            dt,
            k_air,
            rho_cp,
            tau0,
            pr_t: 0.85,
            wall_heat: 0.0,
            open_heat: 0.0,
            stored: 0.0,
            source_heat: 0.0,
            row_sums: Vec::new(),
            flux: Vec::new(),
        }
    }

    /// Air diffusivity in lattice units.
    pub fn alpha_lb(&self) -> f64 {
        self.k_air / self.rho_cp * self.dt / (self.dx * self.dx)
    }

    /// Makes body `tag` a conducting solid.
    pub fn set_solid(&mut self, tag: u16, k: f64) {
        for c in 0..self.kind.len() {
            if self.body[c] == tag && self.kind[c] != T_AIR {
                self.kind[c] = T_SOLID;
                self.k[c] = k as f32;
            }
        }
    }

    /// Holds body `tag` at temperature `t`.
    pub fn set_fixed(&mut self, tag: u16, t: f64) {
        for c in 0..self.kind.len() {
            if self.body[c] == tag && self.kind[c] != T_AIR {
                self.kind[c] = T_FIXED;
                self.t[c] = t;
            }
        }
    }

    /// Spreads `watts` evenly over the cells of body `tag`. Returns the cell
    /// count (0: the body has no cell on this grid).
    pub fn set_power(&mut self, tag: u16, watts: f64) -> usize {
        let n = (0..self.kind.len()).filter(|c| self.body[*c] == tag && self.kind[*c] == T_SOLID).count();
        for c in 0..self.kind.len() {
            if self.body[c] == tag && self.kind[c] == T_SOLID {
                self.source[c] = (watts / n as f64) as f32;
            }
        }
        n
    }

    /// Switches radiation to ambient on for body `tag`.
    pub fn set_emissivity(&mut self, tag: u16, e: f64) {
        if self.emissivity.is_empty() {
            self.emissivity = vec![0.0; self.kind.len()];
        }
        for c in 0..self.kind.len() {
            if self.body[c] == tag {
                self.emissivity[c] = e as f32;
            }
        }
    }

    /// Hottest cell of body `tag`: (temperature, cell).
    pub fn max_of(&self, tag: u16) -> Option<(f64, usize)> {
        let mut best: Option<(f64, usize)> = None;
        for c in 0..self.kind.len() {
            if self.body[c] == tag && self.kind[c] == T_SOLID && best.map_or(true, |b| self.t[c] > b.0) {
                best = Some((self.t[c], c));
            }
        }
        best
    }

    fn fill_ghosts(&mut self) {
        let s = self.s;
        let stride = [1, s[0], s[0] * s[1]];
        for axis in 0..3 {
            if !self.periodic[axis] {
                continue;
            }
            let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
            for jb in 0..s[b] {
                for ja in 0..s[a] {
                    let base = ja * stride[a] + jb * stride[b];
                    for (dst, src) in [(0, s[axis] - 2), (s[axis] - 1, 1)] {
                        let (d, r) = (base + dst * stride[axis], base + src * stride[axis]);
                        if self.kind[d] == T_NONE || self.kind[d] == T_AIR {
                            // A ghost mirrors its source cell.
                            self.t[d] = self.t[r];
                            self.kind[d] = if self.kind[r] == T_AIR { T_AIR } else { self.kind[d] };
                        }
                    }
                }
            }
        }
    }

    /// Whether air cell `c` looks out of the box along axis direction `d`
    /// with nothing in the way (radiation to ambient needs that).
    fn sees_out(&self, mut c: usize, d: usize) -> bool {
        let s = self.s;
        loop {
            let p = [c % s[0], (c / s[0]) % s[1], c / (s[0] * s[1])];
            if (0..3).any(|a| p[a] == 0 || p[a] == s[a] - 1) {
                return true;
            }
            if self.kind[c] != T_AIR {
                return false;
            }
            c = (c as isize + self.off[d]) as usize;
        }
    }

    /// Wall distance (fraction of the cell spacing) from air cell `c` along
    /// axis direction `d` (1..=6), or `None` if that link is open air.
    #[inline]
    fn wall_q<R: Real>(lat: &Lattice<R>, c: usize, d: usize) -> Option<f64> {
        let k = lat.kind[c];
        if k == FLUID || k >= GHOST {
            return None;
        }
        let e = &lat.bcells[k as usize - 1];
        (e.link[d] == L_WALL).then(|| e.q[d] as f64)
    }

    /// Mass that crossed each cell's +x, +y, +z face in the flow step just
    /// taken, from the solver's own populations (`Lattice::step` keeps the
    /// ones it started from): the link along the axis, plus the diagonal
    /// links that pass the face. A diagonal link goes half by each of its
    /// two ways round the corner, or all by one way when the other is
    /// walled off. The six face values of a cell add up to its change of
    /// density exactly (but for open boundaries and for diagonal links
    /// walled off both ways, which `step_air` books separately).
    fn face_fluxes<R: Real>(&mut self, lat: &Lattice<R>, par: &Par) {
        use crate::collide::{C, OPP, Q};
        use crate::lattice::L_FLUID;
        let n = self.kind.len();
        if self.flux.len() != n {
            self.flux = vec![[0.0; 3]; n];
        }
        let s = self.s;
        let kind = &self.kind;
        let fold = &lat.g;
        let loff = lat.off;
        // Per axis: (axis link, [(side link, diagonal link); 4]).
        let dir_of = |v: [i32; 3]| (0..Q).find(|i| C[*i] == v).unwrap();
        let mut table = [(0usize, [(0usize, 0usize); 4]); 3];
        for a in 0..3 {
            let mut ea = [0; 3];
            ea[a] = 1;
            table[a].0 = dir_of(ea);
            let mut m = 0;
            for b in 0..3 {
                for sign in [1, -1] {
                    if b != a {
                        let mut eb = [0; 3];
                        eb[b] = sign;
                        table[a].1[m] = (dir_of(eb), dir_of([ea[0] + eb[0], ea[1] + eb[1], ea[2] + eb[2]]));
                        m += 1;
                    }
                }
            }
        }
        // Whether the link from `c` along `i` joins two air cells freely.
        let open = |c: usize, i: usize| -> bool {
            let nb = (c as isize + loff[i]) as usize;
            if nb >= n || kind[c] != T_AIR || kind[nb] != T_AIR {
                return false;
            }
            let k = lat.kind[c];
            k == FLUID || k >= GHOST || lat.bcells[k as usize - 1].link[i] == L_FLUID
        };
        let net = |c: usize, i: usize| -> f64 { fold[c * Q + i].f64() - fold[(c as isize + loff[i]) as usize * Q + OPP[i]].f64() };
        let out = PtrMut(self.flux.as_mut_ptr());
        par.for_ranges(s[1] * s[2], 16, |r0, r1| {
            let out = out;
            for row in r0..r1 {
                let (y, z) = (row % s[1], row / s[1]);
                for x in 0..s[0] {
                    let c = x + s[0] * row;
                    let mut f = [0.0f32; 3];
                    let inner = x > 0 && x < s[0] - 1 && y > 0 && y < s[1] - 1 && z > 0 && z < s[2] - 1;
                    if inner && lat.kind[c] < GHOST && kind[c] == T_AIR {
                        for a in 0..3 {
                            let (ia, sides) = table[a];
                            let nb = (c as isize + loff[ia]) as usize;
                            if !open(c, ia) {
                                continue;
                            }
                            let mut m = net(c, ia);
                            // Plain air all round: every way is free.
                            let plain = lat.kind[c] == FLUID && lat.kind[nb] == FLUID && sides.iter().all(|(ib, _)| lat.kind[(c as isize + loff[*ib]) as usize] == FLUID && lat.kind[(nb as isize + loff[*ib]) as usize] == FLUID);
                            for (ib, id) in sides {
                                if plain {
                                    let src = (c as isize - loff[ib]) as usize;
                                    m += 0.5 * (net(c, id) + net(src, id));
                                    continue;
                                }
                                // The link from c round the corner, a first.
                                if open(c, id) && open(nb, ib) {
                                    let other = open(c, ib) && open((c as isize + loff[ib]) as usize, ia);
                                    m += if other { 0.5 } else { 1.0 } * net(c, id);
                                }
                                // The link from the cell behind (against b)
                                // that turns the corner in c.
                                let src = c as isize - loff[ib];
                                if src >= 0 {
                                    let src = src as usize;
                                    if open(src, id) && open(src, ib) {
                                        let other = open(src, ia) && open((src as isize + loff[ia]) as usize, ib);
                                        m += if other { 0.5 } else { 1.0 } * net(src, id);
                                    }
                                }
                            }
                            f[a] = m as f32;
                        }
                    }
                    // SAFETY: one thread writes row `row`.
                    unsafe { *out.0.add(c) = f };
                }
            }
        });
        // Periodic ghosts carry their mirror cell's faces.
        for &(d, r) in &lat.ghosts {
            self.flux[d as usize] = self.flux[r as usize];
        }
    }

    /// One time step of the air temperature, carried by the flow's own
    /// mass flux through the faces of each cell (`face_fluxes`), with a
    /// limited second-order upwind value on each face. Those fluxes add up
    /// to the cell's change of density, so the scheme conserves
    /// `density x temperature` to rounding and a uniform temperature
    /// stays uniform. Mass that enters through an open boundary carries
    /// that boundary's temperature; mass that leaves carries the cell's.
    /// Call after every flow step.
    pub fn step_air<R: Real>(&mut self, lat: &Lattice<R>, par: &Par) {
        use crate::collide::Q;
        use crate::lattice::L_BC;
        let s = self.s;
        let rows = s[1] * s[2];
        let a0 = self.alpha_lb();
        // Six faces at most 0.06 each leave room for the carried part.
        let nsub = ((a0 * 17.0).ceil() as usize).max(1);
        let a0 = a0 / nsub as f64;
        let cfl = 1.0 / nsub as f64;
        let kair = self.k_air;
        let (tau0, prt) = (self.tau0, self.pr_t);
        let have_tau = !lat.tau_out.is_empty();
        let src_scale = self.dt / nsub as f64 / (self.rho_cp * self.dx.powi(3));
        let off = self.off;
        let ambient = self.ambient;
        // Before the first flow step nothing has moved.
        let moving = lat.steps > 0;
        if moving {
            self.face_fluxes(lat, par);
        }
        let (fold, fnew) = (&lat.g, &lat.f);
        let loff = lat.off;
        if self.row_sums.len() != rows {
            self.row_sums = vec![[0.0; 3]; rows];
        }
        let (mut wall_heat, mut open_heat, mut stored) = (0.0, 0.0, 0.0);
        for sub in 0..nsub {
            self.fill_ghosts();
            let t = Ptr(self.t.as_ptr());
            let out = PtrMut(self.scratch.as_mut_ptr());
            let sums = PtrMut(self.row_sums.as_mut_ptr());
            let kind = &self.kind;
            let ks = &self.k;
            let source = &self.source;
            let flux = &self.flux;
            let (w0, w1) = (sub as f64 * cfl, (sub + 1) as f64 * cfl);
            par.for_ranges(rows, 16, |r0, r1| {
                let (t, out, sums) = (t, out, sums);
                for row in r0..r1 {
                    let (y, z) = (row % s[1], row / s[1]);
                    let (mut heat, mut left, mut kept) = (0.0, 0.0, 0.0);
                    for x in 0..s[0] {
                        let c = x + s[0] * row;
                        // SAFETY: neighbours are read only for interior cells;
                        // this thread alone writes row `row`.
                        unsafe {
                            let tp = *t.0.add(c);
                            if kind[c] != T_AIR || x == 0 || x == s[0] - 1 || y == 0 || y == s[1] - 1 || z == 0 || z == s[2] - 1 {
                                *out.0.add(c) = tp;
                                continue;
                            }
                            let lk = lat.kind[c];
                            let rec = if lk != FLUID && lk < GHOST { Some(&lat.bcells[lk as usize - 1]) } else { None };
                            let mut acc = source[c] as f64 * src_scale;
                            // Eddy diffusivity from the flow's eddy viscosity;
                            // the damping layer's extra is not turbulence.
                            let eddy = |c: usize| {
                                if !have_tau {
                                    return 0.0;
                                }
                                let k = lat.kind[c];
                                let damp = if k != FLUID && k < GHOST { lat.bcells[k as usize - 1].sponge as f64 } else { 0.0 };
                                ((lat.tau_out[c] as f64 - tau0 - damp) / 3.0).max(0.0) / prt
                            };
                            let at_p = eddy(c);
                            let (mut ra, mut rb) = (1.0, 1.0);
                            let mut msum = 0.0;
                            if moving {
                                let (mut da, mut db) = (0.0, 0.0);
                                for i in 0..Q {
                                    da += fold[c * Q + i].f64();
                                    db += fnew[c * Q + i].f64();
                                }
                                ra = 1.0 + da + (db - da) * w0;
                                rb = 1.0 + da + (db - da) * w1;
                            }
                            let (mut wsum, mut wt) = (0.0, 0.0);
                            for d in AXIS_DIRS {
                                let nb = (c as isize + off[d]) as usize;
                                let axis = (d - 1) / 2;
                                let wall = Self::wall_q(lat, c, d);
                                match (kind[nb], wall) {
                                    (T_AIR, None) => {
                                        let tn = *t.0.add(nb);
                                        // Capped so that the six faces and the
                                        // outflow together leave the cell a
                                        // positive weight.
                                        let a = (a0 + 0.5 * (at_p + eddy(nb)) * cfl).min(0.06);
                                        acc += a * (tn - tp);
                                        // Mass leaving through this face.
                                        let m = if !moving {
                                            0.0
                                        } else if d % 2 == 1 {
                                            flux[c][axis] as f64 * cfl
                                        } else {
                                            -(flux[nb][axis] as f64) * cfl
                                        };
                                        if m == 0.0 {
                                            continue;
                                        }
                                        msum += m;
                                        // Limited upwind face value.
                                        let tf = if m >= 0.0 {
                                            let far = (c as isize - off[d]) as usize;
                                            if kind[far] == T_AIR && Self::wall_q(lat, c, opp_axis(d)).is_none() {
                                                let r = (tp - *t.0.add(far)) / (tn - tp);
                                                tp + 0.5 * limiter(r) * (tn - tp)
                                            } else {
                                                tp
                                            }
                                        } else {
                                            let far = (nb as isize + off[d]) as usize;
                                            if far < kind.len() && kind[far] == T_AIR && lat.kind[nb] < GHOST && Self::wall_q(lat, nb, d).is_none() {
                                                let r = (tn - *t.0.add(far)) / (tp - tn);
                                                tn + 0.5 * limiter(r) * (tp - tn)
                                            } else {
                                                tn
                                            }
                                        };
                                        acc -= m * tf;
                                    }
                                    (T_SOLID, w) | (T_FIXED, w) => {
                                        let q = w.unwrap_or(0.5).max(0.02);
                                        let ratio = if kind[nb] == T_FIXED { 0.0 } else { kair / ks[nb] as f64 };
                                        let a = a0 / (q + (1.0 - q) * ratio);
                                        wsum += a;
                                        wt += a * *t.0.add(nb);
                                    }
                                    _ => {}
                                }
                            }
                            if moving {
                                // What crossed the cell's boundary otherwise
                                // (open boundaries), from its change of
                                // density: leaving air carries the cell's
                                // temperature, entering air the boundary's.
                                let rest = (ra - rb) - msum;
                                let mut ti = tp;
                                if rest < 0.0 {
                                    let (mut sum, mut cnt) = (0.0, 0.0);
                                    for i in 1..Q {
                                        let nb = (c as isize + loff[i]) as usize;
                                        if kind[nb] == T_OPEN && rec.map_or(true, |e| e.link[i] >= L_BC) {
                                            sum += *t.0.add(nb);
                                            cnt += 1.0;
                                        }
                                    }
                                    if cnt > 0.0 {
                                        ti = sum / cnt;
                                    }
                                }
                                acc -= rest * ti;
                                left += rest * (ti - ambient);
                            }
                            // Wall terms implicitly: stable for any wall distance.
                            let tn = (ra * tp + acc + wt) / (rb + wsum);
                            heat += wt - wsum * tn;
                            kept += rb * (tn - ambient) - ra * (tp - ambient);
                            *out.0.add(c) = tn;
                        }
                    }
                    // SAFETY: one thread writes row `row`.
                    unsafe { *sums.0.add(row) = [heat, left, kept] };
                }
            });
            // Summed in row order: the same bits for any thread count.
            for r in &self.row_sums {
                wall_heat += r[0];
                open_heat += r[1];
                stored += r[2];
            }
            std::mem::swap(&mut self.t, &mut self.scratch);
        }
        let w = self.rho_cp * self.dx.powi(3) / self.dt;
        self.wall_heat = wall_heat * w;
        self.open_heat = open_heat * w;
        self.stored = stored * w;
        self.source_heat = self.kind.iter().zip(&self.source).filter(|(k, _)| **k == T_AIR).map(|(_, s)| *s as f64).sum();
    }

    /// Writes the buoyancy force of every air cell into the lattice's force
    /// field: `-beta (T - t_ref) g`, with `g` in lattice units.
    pub fn buoyancy<R: Real>(&self, lat: &mut Lattice<R>, g_lb: [f64; 3], beta: f64, t_ref: f64, par: &Par) {
        lat.enable_force();
        let s = self.s;
        let f = PtrMut(lat.force.as_mut_ptr());
        let (kind, t) = (&self.kind, &self.t);
        par.for_ranges(s[1] * s[2], 16, |r0, r1| {
            let f = f;
            for c in r0 * s[0]..r1 * s[0] {
                let b = if kind[c] == T_AIR { -beta * (t[c] - t_ref) } else { 0.0 };
                // SAFETY: each row is written by one thread.
                unsafe { *f.0.add(c) = [R::of(b * g_lb[0]), R::of(b * g_lb[1]), R::of(b * g_lb[2])] };
            }
        });
    }

    /// Conductance (W/K) between solid cell `c` and its neighbour along `d`,
    /// and whether the neighbour is an unknown (another solid cell).
    fn conductance<R: Real>(&self, lat: Option<&Lattice<R>>, c: usize, d: usize) -> (f64, bool) {
        let nb = (c as isize + self.off[d]) as usize;
        let kp = self.k[c] as f64;
        match self.kind[nb] {
            T_SOLID => {
                let kn = self.k[nb] as f64;
                (2.0 * kp * kn / (kp + kn) * self.dx, true)
            }
            T_FIXED => (2.0 * kp * self.dx, false),
            T_AIR => {
                let q = lat.and_then(|l| Self::wall_q(l, nb, opp_axis(d))).unwrap_or(0.5).max(0.02);
                (self.dx / (q / self.k_air + (1.0 - q) / kp), false)
            }
            _ => (0.0, false),
        }
    }

    /// Steady conduction in all solid cells against the temperatures of the
    /// air and fixed cells around them. `relax` in (0, 1] blends with the
    /// previous solid temperatures.
    pub fn solve_solids<R: Real>(&mut self, lat: Option<&Lattice<R>>, tol: f64, max_iter: usize, relax: f64) -> SolidSolve {
        let n = self.kind.len();
        let cells: Vec<u32> = (0..n).filter(|c| self.kind[*c] == T_SOLID).map(|c| c as u32).collect();
        let m = cells.len();
        if m == 0 {
            return SolidSolve { converged: true, ..SolidSolve::default() };
        }
        let mut index = vec![u32::MAX; n];
        for (i, c) in cells.iter().enumerate() {
            index[*c as usize] = i as u32;
        }
        // Rows: diagonal, six neighbour conductances (0 if not an unknown).
        let mut diag = vec![0.0f64; m];
        let mut nbr = vec![[(u32::MAX, 0.0f64); 6]; m];
        let mut rhs = vec![0.0f64; m];
        let mut rad = vec![0.0f64; m];
        let ta = self.ambient + 273.15;
        for (i, c) in cells.iter().enumerate() {
            let c = *c as usize;
            rhs[i] = self.source[c] as f64;
            for (j, d) in AXIS_DIRS.iter().enumerate() {
                let nb = (c as isize + self.off[*d]) as usize;
                let (g, unknown) = self.conductance(lat, c, *d);
                diag[i] += g;
                if unknown {
                    nbr[i][j] = (index[nb], g);
                } else {
                    rhs[i] += g * self.t[nb];
                }
                if !self.emissivity.is_empty() && self.kind[nb] == T_AIR && self.emissivity[c] > 0.0 && self.sees_out(nb, *d) {
                    let ts = self.t[c] + 273.15;
                    let h = self.emissivity[c] as f64 * STEFAN_BOLTZMANN * (ts * ts + ta * ta) * (ts + ta);
                    let g = h * self.dx * self.dx;
                    diag[i] += g;
                    rhs[i] += g * self.ambient;
                    rad[i] += g;
                }
            }
        }
        // Connected solids with no way out for heat have no steady state.
        let mut root: Vec<u32> = (0..m as u32).collect();
        fn find(root: &mut [u32], mut i: u32) -> u32 {
            while root[i as usize] != i {
                root[i as usize] = root[root[i as usize] as usize];
                i = root[i as usize];
            }
            i
        }
        for i in 0..m {
            for (j, _) in nbr[i] {
                if j != u32::MAX {
                    let (a, b) = (find(&mut root, i as u32), find(&mut root, j));
                    if a != b {
                        root[a.max(b) as usize] = a.min(b);
                    }
                }
            }
        }
        let mut sink = vec![0.0f64; m];
        for i in 0..m {
            let r = find(&mut root, i as u32) as usize;
            sink[r] += diag[i] - nbr[i].iter().filter(|n| n.0 != u32::MAX).map(|n| n.1).sum::<f64>();
        }
        let (mut no_path, mut no_path_at) = (0usize, 0usize);
        for i in 0..m {
            let r = find(&mut root, i as u32) as usize;
            if sink[r] <= 1e-12 * diag[i].max(1e-300) {
                if self.source[cells[i] as usize] != 0.0 {
                    if no_path == 0 {
                        no_path_at = cells[i] as usize;
                    }
                    no_path += 1;
                }
                // Left as it is.
                diag[i] = 1.0;
                nbr[i] = [(u32::MAX, 0.0); 6];
                rhs[i] = self.t[cells[i] as usize];
            }
        }
        let apply = |x: &[f64], y: &mut [f64]| {
            for i in 0..m {
                let mut v = diag[i] * x[i];
                for (j, g) in nbr[i] {
                    if j != u32::MAX {
                        v -= g * x[j as usize];
                    }
                }
                y[i] = v;
            }
        };
        let mut x: Vec<f64> = cells.iter().map(|c| self.t[*c as usize]).collect();
        let old = x.clone();
        let mut r = vec![0.0; m];
        apply(&x, &mut r);
        let mut bn = 0.0;
        for i in 0..m {
            r[i] = rhs[i] - r[i];
            bn += rhs[i] * rhs[i];
        }
        let bn = bn.sqrt().max(1e-300);
        let inv: Vec<f64> = diag.iter().map(|d| if *d > 0.0 { 1.0 / d } else { 0.0 }).collect();
        let mut z: Vec<f64> = (0..m).map(|i| r[i] * inv[i]).collect();
        let mut p = z.clone();
        let mut ap = vec![0.0; m];
        let mut rz: f64 = (0..m).map(|i| r[i] * z[i]).sum();
        let mut iters = 0;
        let mut res = (0..m).map(|i| r[i] * r[i]).sum::<f64>().sqrt() / bn;
        while res > tol && iters < max_iter && rz > 0.0 {
            apply(&p, &mut ap);
            let pap: f64 = (0..m).map(|i| p[i] * ap[i]).sum();
            if pap <= 0.0 {
                break;
            }
            let alpha = rz / pap;
            let mut rr = 0.0;
            for i in 0..m {
                x[i] += alpha * p[i];
                r[i] -= alpha * ap[i];
                rr += r[i] * r[i];
                z[i] = r[i] * inv[i];
            }
            let rz2: f64 = (0..m).map(|i| r[i] * z[i]).sum();
            let beta = rz2 / rz;
            rz = rz2;
            for i in 0..m {
                p[i] = z[i] + beta * p[i];
            }
            res = rr.sqrt() / bn;
            iters += 1;
        }
        let mut change: f64 = 0.0;
        let mut radiated = 0.0;
        for (i, c) in cells.iter().enumerate() {
            let v = old[i] + relax * (x[i] - old[i]);
            change = change.max((v - old[i]).abs());
            self.t[*c as usize] = v;
            radiated += rad[i] * (v - self.ambient);
        }
        SolidSolve { cells: m, iters, rel_res: res, change, converged: res <= tol && res.is_finite(), no_path, no_path_at, radiated }
    }

    /// Conductance (W/K) from the solid cells of body `tag` to the air cells
    /// next to them: the heat it passes per kelvin if all that air were at
    /// one temperature.
    pub fn air_conductance<R: Real>(&self, lat: Option<&Lattice<R>>, tag: u16) -> f64 {
        let mut g = 0.0;
        for c in 0..self.kind.len() {
            if self.body[c] == tag && self.kind[c] == T_SOLID {
                for d in AXIS_DIRS {
                    let nb = (c as isize + self.off[d]) as usize;
                    if nb < self.kind.len() && self.kind[nb] == T_AIR {
                        g += self.conductance(lat, c, d).0;
                    }
                }
            }
        }
        g
    }

    /// Heat now leaving the solid and fixed cells of body `tag` into air, W
    /// (conduction only).
    pub fn heat_to_air<R: Real>(&self, lat: Option<&Lattice<R>>, tag: u16) -> f64 {
        let mut q = 0.0;
        for c in 0..self.kind.len() {
            if self.body[c] != tag || (self.kind[c] != T_SOLID && self.kind[c] != T_FIXED) {
                continue;
            }
            for d in AXIS_DIRS {
                let nb = (c as isize + self.off[d]) as usize;
                if nb >= self.kind.len() || self.kind[nb] != T_AIR {
                    continue;
                }
                let g = if self.kind[c] == T_FIXED {
                    let qd = lat.and_then(|l| Self::wall_q(l, nb, opp_axis(d))).unwrap_or(0.5).max(0.02);
                    self.dx * self.k_air / qd
                } else {
                    self.conductance(lat, c, d).0
                };
                q += g * (self.t[c] - self.t[nb]);
            }
        }
        q
    }
}

/// The opposite axis direction (1 <-> 2, 3 <-> 4, 5 <-> 6).
#[inline]
fn opp_axis(d: usize) -> usize {
    if d % 2 == 1 {
        d + 1
    } else {
        d - 1
    }
}
