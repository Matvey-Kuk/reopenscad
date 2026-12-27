//! D3Q19 constants and collision models behind one trait.
//!
//! Populations are stored as the difference from the rest weights
//! (`h_i = f_i - w_i`), so `f32` keeps its digits for small pressures.
use crate::real::Real;

pub const Q: usize = 19;
/// Lattice directions. Pairs (1,2), (3,4), ... are opposite.
pub const C: [[i32; 3]; Q] = [
    [0, 0, 0],
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
    [1, 1, 0],
    [-1, -1, 0],
    [1, -1, 0],
    [-1, 1, 0],
    [1, 0, 1],
    [-1, 0, -1],
    [1, 0, -1],
    [-1, 0, 1],
    [0, 1, 1],
    [0, -1, -1],
    [0, 1, -1],
    [0, -1, 1],
];
pub const W: [f64; Q] = {
    let mut w = [1.0 / 36.0; Q];
    w[0] = 1.0 / 3.0;
    let mut i = 1;
    while i < 7 {
        w[i] = 1.0 / 18.0;
        i += 1;
    }
    w
};
pub const OPP: [usize; Q] = [0, 2, 1, 4, 3, 6, 5, 8, 7, 10, 9, 12, 11, 14, 13, 16, 15, 18, 17];
const CF: [[f64; 3]; Q] = {
    let mut c = [[0.0; 3]; Q];
    let mut i = 0;
    while i < Q {
        c[i] = [C[i][0] as f64, C[i][1] as f64, C[i][2] as f64];
        i += 1;
    }
    c
};

/// Third-order Hermite combinations D3Q19 can carry, already multiplied by
/// the weight and the projection factor (27/2 for sums, 9/2 for differences).
/// Order: xxy+yzz, xzz+xyy, yyz+xxz, xxy-yzz, xzz-xyy, yyz-xxz.
pub const T3: [[f64; Q]; 6] = {
    let mut t = [[0.0; Q]; 6];
    let mut i = 0;
    while i < Q {
        let (x, y, z) = (CF[i][0], CF[i][1], CF[i][2]);
        let cs2 = 1.0 / 3.0;
        let xxy = (x * x - cs2) * y;
        let yzz = (z * z - cs2) * y;
        let xzz = (z * z - cs2) * x;
        let xyy = (y * y - cs2) * x;
        let yyz = (y * y - cs2) * z;
        let xxz = (x * x - cs2) * z;
        t[0][i] = W[i] * 13.5 * (xxy + yzz);
        t[1][i] = W[i] * 13.5 * (xzz + xyy);
        t[2][i] = W[i] * 13.5 * (yyz + xxz);
        t[3][i] = W[i] * 4.5 * (xxy - yzz);
        t[4][i] = W[i] * 4.5 * (xzz - xyy);
        t[5][i] = W[i] * 4.5 * (yyz - xxz);
        i += 1;
    }
    t
};

/// Density, velocity and non-equilibrium stress of one cell.
#[derive(Clone, Copy)]
pub struct Moments<R> {
    pub drho: R,
    pub rho: R,
    pub u: [R; 3],
    /// xx, yy, zz, xy, xz, yz
    pub pi: [R; 6],
}

/// Moments of pre-collision populations; `force` is the body force density
/// (half of it is added to the momentum, Guo's scheme).
#[inline(always)]
pub fn moments<R: Real>(h: &[R; Q], force: [R; 3]) -> Moments<R> {
    let half = R::of(0.5);
    let a = h[7] + h[8];
    let b = h[9] + h[10];
    let c = h[11] + h[12];
    let d = h[13] + h[14];
    let e = h[15] + h[16];
    let g = h[17] + h[18];
    let sxx = h[1] + h[2] + a + b + c + d;
    let syy = h[3] + h[4] + a + b + e + g;
    let szz = h[5] + h[6] + c + d + e + g;
    let drho = h[0] + h[1] + h[2] + h[3] + h[4] + h[5] + h[6] + a + b + c + d + e + g;
    let jx = h[1] - h[2] + h[7] - h[8] + h[9] - h[10] + h[11] - h[12] + h[13] - h[14];
    let jy = h[3] - h[4] + h[7] - h[8] - h[9] + h[10] + h[15] - h[16] + h[17] - h[18];
    let jz = h[5] - h[6] + h[11] - h[12] - h[13] + h[14] + h[15] - h[16] - h[17] + h[18];
    let rho = R::ONE + drho;
    let inv = R::ONE / rho;
    let u = [(jx + half * force[0]) * inv, (jy + half * force[1]) * inv, (jz + half * force[2]) * inv];
    let p = drho * R::of(1.0 / 3.0);
    let pi = [
        sxx - p - rho * u[0] * u[0],
        syy - p - rho * u[1] * u[1],
        szz - p - rho * u[2] * u[2],
        a - b - rho * u[0] * u[1],
        c - d - rho * u[0] * u[2],
        e - g - rho * u[1] * u[2],
    ];
    Moments { drho, rho, u, pi }
}

/// Relaxation time with the Smagorinsky eddy viscosity added.
/// `smag` is `18 sqrt(2) Cs^2`; zero switches the closure off.
#[inline(always)]
pub fn tau_eff<R: Real>(tau0: R, smag: R, m: &Moments<R>) -> R {
    if smag > R::ZERO {
        let p = &m.pi;
        let two = R::of(2.0);
        let n = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2] + two * (p[3] * p[3] + p[4] * p[4] + p[5] * p[5])).sqrt();
        R::of(0.5) * (tau0 + (tau0 * tau0 + smag * n / m.rho).sqrt())
    } else {
        tau0
    }
}

/// Relaxation time of a cell. `extra` at or above zero is added to the
/// eddy-viscosity value (sponge zones). A negative `extra` marks a cell
/// next to a wall, `-(1 + sponge)`: there the eddy viscosity of the bulk
/// model is far too large (it sees the whole wall shear as turbulence, and
/// a duct at Reynolds 7 400 on 12 cells lost ten times the pressure it
/// should), so the viscosity is instead set to what makes the no-slip
/// wall pull on the air as hard as a turbulent wall layer does: the
/// Werner-Wengle wall law (linear to y+ 11.8, then the 1/7 power law)
/// for the speed at the cell centre, half a cell from the wall. In slow
/// flow that is the air's own viscosity, exactly.
#[inline(always)]
pub fn tau_cell<R: Real>(tau0: R, smag: R, m: &Moments<R>, extra: R) -> R {
    if extra >= R::ZERO {
        return tau_eff(tau0, smag, m) + extra;
    }
    let sponge = -extra - R::ONE;
    if !(smag > R::ZERO) {
        return tau0 + sponge;
    }
    let nu = (tau0.f64() - 0.5) / 3.0;
    let u = m.u;
    let up = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).f64().sqrt();
    // Cell height 1, centre at 1/2. Below this speed the layer is linear.
    const A: f64 = 8.3;
    const B: f64 = 1.0 / 7.0;
    let limit = 0.5 * nu * A.powf(2.0 / (1.0 - B));
    if up <= limit || nu <= 0.0 {
        return tau0 + sponge;
    }
    let shear = (0.5 * (1.0 - B) * A.powf((1.0 + B) / (1.0 - B)) * nu.powf(1.0 + B) + (1.0 + B) / A * nu.powf(B) * up).powf(2.0 / (1.0 + B));
    let nu_wall = (0.5 * shear / up).max(nu);
    R::of(0.5 + 3.0 * nu_wall) + sponge
}

pub fn smag_factor(cs: f64) -> f64 {
    18.0 * std::f64::consts::SQRT_2 * cs * cs
}

/// Second-order equilibrium as a difference from the rest weights.
#[inline(always)]
pub fn equilibrium<R: Real>(drho: R, u: [R; 3]) -> [R; Q] {
    let rho = R::ONE + drho;
    let usq = R::of(1.5) * (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]);
    let mut h = [R::ZERO; Q];
    for i in 0..Q {
        let cu = R::of(CF[i][0]) * u[0] + R::of(CF[i][1]) * u[1] + R::of(CF[i][2]) * u[2];
        h[i] = R::of(W[i]) * (drho + rho * (R::of(3.0) * cu + R::of(4.5) * cu * cu - usq));
    }
    h
}

/// A collision model: relaxes one cell in place and returns
/// `[rho, ux, uy, uz, tau]` (tau includes the eddy viscosity).
pub trait Collision<R: Real>: Copy + Send + Sync {
    const NAME: &'static str;
    /// `tau`: relaxation time for the molecular viscosity (`3 nu + 1/2`);
    /// `cs`: Smagorinsky constant, 0 for none.
    fn new(tau: f64, cs: f64) -> Self;
    /// `extra_tau` is added to the relaxation time (sponge zones).
    fn collide(&self, h: &mut [R; Q], force: [R; 3], extra_tau: R) -> [R; 5];
    /// The same model with the eddy viscosity's length scale squared
    /// multiplied by `g` (`Lattice::mix`).
    fn gain(self, g: R) -> Self;
}

/// Two-relaxation-time. `magic` is the product that fixes the second rate
/// (3/16 puts flat walls exactly half-way); a negative value gives plain BGK.
#[derive(Clone, Copy)]
pub struct Trt<R> {
    pub tau: R,
    pub smag: R,
    pub magic: R,
}

impl<R: Real> Trt<R> {
    pub fn with_magic(tau: f64, cs: f64, magic: f64) -> Self {
        Trt { tau: R::of(tau), smag: R::of(smag_factor(cs)), magic: R::of(magic) }
    }
}

impl<R: Real> Collision<R> for Trt<R> {
    const NAME: &'static str = "TRT";
    fn gain(mut self, g: R) -> Self {
        self.smag = self.smag * g;
        self
    }
    fn new(tau: f64, cs: f64) -> Self {
        Self::with_magic(tau, cs, 3.0 / 16.0)
    }
    #[inline(always)]
    fn collide(&self, h: &mut [R; Q], f: [R; 3], extra_tau: R) -> [R; 5] {
        let m = moments(h, f);
        let half = R::of(0.5);
        let tau = tau_cell(self.tau, self.smag, &m, extra_tau);
        let op = R::ONE / tau;
        let om = if self.magic < R::ZERO { op } else { R::ONE / (half + self.magic / (tau - half)) };
        let u = m.u;
        let usq = R::of(1.5) * (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]);
        let uf = u[0] * f[0] + u[1] * f[1] + u[2] * f[2];
        let (gp, gm) = (R::ONE - half * op, R::ONE - half * om);
        let w0 = R::of(W[0]);
        h[0] = h[0] - op * (h[0] - w0 * (m.drho - m.rho * usq)) - gp * w0 * R::of(3.0) * uf;
        let mut i = 1;
        while i < Q {
            let j = i + 1;
            let w = R::of(W[i]);
            let cu = R::of(CF[i][0]) * u[0] + R::of(CF[i][1]) * u[1] + R::of(CF[i][2]) * u[2];
            let cf = R::of(CF[i][0]) * f[0] + R::of(CF[i][1]) * f[1] + R::of(CF[i][2]) * f[2];
            let eqp = w * (m.drho + m.rho * (R::of(4.5) * cu * cu - usq));
            let eqm = w * m.rho * R::of(3.0) * cu;
            let hp = half * (h[i] + h[j]);
            let hm = half * (h[i] - h[j]);
            let a = gp * w * (R::of(9.0) * cu * cf - R::of(3.0) * uf) - op * (hp - eqp);
            let b = gm * w * R::of(3.0) * cf - om * (hm - eqm);
            h[i] = h[i] + a + b;
            h[j] = h[j] + a - b;
            i += 2;
        }
        [m.rho, u[0], u[1], u[2], tau]
    }
}

/// Plain single-relaxation-time (BGK), for the stability comparison only.
#[derive(Clone, Copy)]
pub struct Bgk<R>(pub Trt<R>);
impl<R: Real> Collision<R> for Bgk<R> {
    const NAME: &'static str = "BGK";
    fn gain(self, g: R) -> Self {
        Bgk(self.0.gain(g))
    }
    fn new(tau: f64, cs: f64) -> Self {
        Bgk(Trt::with_magic(tau, cs, -1.0))
    }
    #[inline(always)]
    fn collide(&self, h: &mut [R; Q], f: [R; 3], extra_tau: R) -> [R; 5] {
        self.0.collide(h, f, extra_tau)
    }
}

/// Regularised collision: the non-equilibrium part is rebuilt from the stress
/// before relaxing, which removes the modes that make BGK and TRT blow up.
/// `ORDER3` adds the third-order terms D3Q19 can carry, in the equilibrium
/// and (by recursion) in the non-equilibrium part: "recursive regularised".
/// `BULK` relaxes the trace of the stress fully each step (bulk viscosity
/// 1/6), which damps pressure waves without touching the shear viscosity.
#[derive(Clone, Copy)]
pub struct Reg<R, const ORDER3: bool, const BULK: bool> {
    pub tau: R,
    pub smag: R,
}
/// Projection-regularised, second order (Latt and Chopard).
pub type Rlb<R> = Reg<R, false, false>;
/// Recursive-regularised with third-order terms (Malaspinas; Jacob et al.).
pub type Rr3<R> = Reg<R, true, false>;
/// `Rr3` with the bulk part of the stress relaxed fully.
pub type Rr3b<R> = Reg<R, true, true>;
/// `Rlb` with the bulk part of the stress relaxed fully.
pub type Rlbb<R> = Reg<R, false, true>;

impl<R: Real, const ORDER3: bool, const BULK: bool> Collision<R> for Reg<R, ORDER3, BULK> {
    fn gain(mut self, g: R) -> Self {
        self.smag = self.smag * g;
        self
    }
    const NAME: &'static str = match (ORDER3, BULK) {
        (true, false) => "RR3",
        (false, false) => "RLB",
        (true, true) => "RR3B",
        (false, true) => "RLBB",
    };
    fn new(tau: f64, cs: f64) -> Self {
        Reg { tau: R::of(tau), smag: R::of(smag_factor(cs)) }
    }
    #[inline(always)]
    fn collide(&self, h: &mut [R; Q], f: [R; 3], extra_tau: R) -> [R; 5] {
        let m = moments(h, f);
        let half = R::of(0.5);
        let tau = tau_cell(self.tau, self.smag, &m, extra_tau);
        let om = R::ONE / tau;
        let keep = R::ONE - om;
        let gs = R::ONE - half * om;
        let u = m.u;
        let mut p = m.pi;
        let usq = R::of(1.5) * (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]);
        let uf = u[0] * f[0] + u[1] * f[1] + u[2] * f[2];
        let tr = (p[0] + p[1] + p[2]) * R::of(1.0 / 3.0);
        if BULK {
            // Only the deviatoric stress survives the collision.
            p[0] = p[0] - tr;
            p[1] = p[1] - tr;
            p[2] = p[2] - tr;
        }
        let two = R::of(2.0);
        let mut a3 = [R::ZERO; 6];
        if ORDER3 {
            let r = m.rho;
            let (ux, uy, uz) = (u[0], u[1], u[2]);
            let xxy = r * ux * ux * uy + keep * (two * ux * p[3] + uy * p[0]);
            let yzz = r * uy * uz * uz + keep * (two * uz * p[5] + uy * p[2]);
            let xzz = r * ux * uz * uz + keep * (two * uz * p[4] + ux * p[2]);
            let xyy = r * ux * uy * uy + keep * (two * uy * p[3] + ux * p[1]);
            let yyz = r * uy * uy * uz + keep * (two * uy * p[5] + uz * p[1]);
            let xxz = r * ux * ux * uz + keep * (two * ux * p[4] + uz * p[0]);
            a3 = [xxy + yzz, xzz + xyy, yyz + xxz, xxy - yzz, xzz - xyy, yyz - xxz];
        }
        // With BULK the stress is trace-free, so its own trace term is zero.
        let trp = if BULK { R::ZERO } else { tr };
        for i in 0..Q {
            let (cx, cy, cz) = (R::of(CF[i][0]), R::of(CF[i][1]), R::of(CF[i][2]));
            let w = R::of(W[i]);
            let cu = cx * u[0] + cy * u[1] + cz * u[2];
            let cf = cx * f[0] + cy * f[1] + cz * f[2];
            let eq = m.drho + m.rho * (R::of(3.0) * cu + R::of(4.5) * cu * cu - usq);
            let ccp = cx * cx * p[0] + cy * cy * p[1] + cz * cz * p[2] + two * (cx * cy * p[3] + cx * cz * p[4] + cy * cz * p[5]);
            let src = R::of(1.5) * cf + gs * (R::of(9.0) * cu * cf - R::of(3.0) * uf);
            let mut v = w * (eq + keep * R::of(4.5) * (ccp - trp) + src);
            if ORDER3 {
                v += R::of(T3[0][i]) * a3[0]
                    + R::of(T3[1][i]) * a3[1]
                    + R::of(T3[2][i]) * a3[2]
                    + R::of(T3[3][i]) * a3[3]
                    + R::of(T3[4][i]) * a3[4]
                    + R::of(T3[5][i]) * a3[5];
            }
            h[i] = v;
        }
        [m.rho, u[0], u[1], u[2], tau]
    }
}

/// The collision models a setup can ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Bgk,
    Trt,
    Rlb,
    Rr3,
    Rlbb,
    Rr3b,
}

impl Model {
    pub fn name(self) -> &'static str {
        match self {
            Model::Bgk => "BGK",
            Model::Trt => "TRT",
            Model::Rlb => "RLB",
            Model::Rr3 => "RR3",
            Model::Rlbb => "RLBB",
            Model::Rr3b => "RR3B",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sums(h: &[f64; Q]) -> (f64, [f64; 3]) {
        let mut r = 0.0;
        let mut j = [0.0; 3];
        for i in 0..Q {
            r += h[i];
            for a in 0..3 {
                j[a] += CF[i][a] * h[i];
            }
        }
        (r, j)
    }

    #[test]
    fn third_order_terms_carry_no_mass_momentum_or_stress() {
        for t in T3.iter() {
            let mut m = [0.0f64; 10];
            for i in 0..Q {
                let c = CF[i];
                m[0] += t[i];
                for a in 0..3 {
                    m[1 + a] += t[i] * c[a];
                }
                m[4] += t[i] * c[0] * c[0];
                m[5] += t[i] * c[1] * c[1];
                m[6] += t[i] * c[2] * c[2];
                m[7] += t[i] * c[0] * c[1];
                m[8] += t[i] * c[0] * c[2];
                m[9] += t[i] * c[1] * c[2];
            }
            assert!(m.iter().all(|v| v.abs() < 1e-15), "{m:?}");
        }
        // Projection: sum_i T3[k][i] * B_k,i = 1 and the six are orthogonal.
        for k in 0..6 {
            for l in 0..6 {
                let mut s = 0.0;
                for i in 0..Q {
                    let bl = if W[i] > 0.0 { T3[l][i] / W[i] / if l < 3 { 13.5 } else { 4.5 } } else { 0.0 };
                    s += T3[k][i] * bl;
                }
                assert!((s - if k == l { 1.0 } else { 0.0 }).abs() < 1e-14, "{k} {l} {s}");
            }
        }
    }

    fn conserves<M: Collision<f64>>() {
        let u0 = [0.03, -0.02, 0.05];
        let mut h = equilibrium(0.01, u0);
        for (i, v) in h.iter_mut().enumerate() {
            *v += 1e-3 * ((i * 7 % 5) as f64 - 2.0);
        }
        let force = [1e-4, -2e-4, 3e-4];
        let (r0, j0) = sums(&h);
        let m = M::new(0.53, 0.1);
        let out = m.collide(&mut h, force, 0.0);
        let (r1, j1) = sums(&h);
        assert!((r1 - r0).abs() < 1e-14, "{} mass", M::NAME);
        for a in 0..3 {
            assert!((j1[a] - j0[a] - force[a]).abs() < 1e-14, "{} momentum {a}", M::NAME);
            assert!((out[1 + a] - (j0[a] + 0.5 * force[a]) / (1.0 + r0)).abs() < 1e-14);
        }
    }

    #[test]
    fn every_model_conserves_mass_and_adds_the_force() {
        conserves::<Bgk<f64>>();
        conserves::<Trt<f64>>();
        conserves::<Rlb<f64>>();
        conserves::<Rr3<f64>>();
        conserves::<Rr3b<f64>>();
        conserves::<Rlbb<f64>>();
    }

    #[test]
    fn equilibrium_is_a_fixed_point() {
        let u0 = [0.04, 0.01, -0.03];
        let h0 = equilibrium::<f64>(0.02, u0);
        for name in ["trt", "rlb"] {
            let mut h = h0;
            if name == "trt" {
                Trt::<f64>::new(0.6, 0.0).collide(&mut h, [0.0; 3], 0.0);
            } else {
                Rlb::<f64>::new(0.6, 0.0).collide(&mut h, [0.0; 3], 0.0);
            }
            for i in 0..Q {
                assert!((h[i] - h0[i]).abs() < 1e-15, "{name} {i}");
            }
        }
    }
}
