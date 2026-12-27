//! 8-node cube element: 24 x 24 stiffness for one material, one formulation
//! and one filled pattern. Local node q = bx + 2 by + 4 bz, dof = 3 q + axis.
use crate::material::{C6, VOIGT};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Formulation {
    /// Trilinear, 2 x 2 x 2 integration. Locks in bending.
    Plain,
    /// Wilson/Taylor incompatible modes (9 internal, condensed out).
    IncompatibleModes,
    /// Mean dilatation (B-bar). Cures volumetric locking only.
    BBar,
    /// Shear strains taken at their mean over the element.
    AssumedShear,
}

pub const FORMS: [Formulation; 4] =
    [Formulation::Plain, Formulation::IncompatibleModes, Formulation::BBar, Formulation::AssumedShear];

impl Formulation {
    pub fn name(self) -> &'static str {
        match self {
            Formulation::Plain => "plain",
            Formulation::IncompatibleModes => "incompatible modes",
            Formulation::BBar => "B-bar",
            Formulation::AssumedShear => "assumed shear",
        }
    }
}

pub struct Element {
    /// 6 x 9: mean of the internal strain modes over the filled part (empty
    /// without internal modes). The strain is B u + (G - mean) alpha.
    pub gmean: Vec<f64>,
    /// 24 x 24, row major.
    pub k: Vec<f64>,
    /// Internal modes from nodal values: alpha = recover * u (9 x 24). Empty if none.
    pub recover: Vec<f64>,
}

/// Local coordinates (-1 or 1) of node q.
pub fn sign(q: usize) -> [f64; 3] {
    [0, 1, 2].map(|a| if q >> a & 1 == 1 { 1.0 } else { -1.0 })
}

/// Shape function gradients d N_q / d x_a at local point `xi`.
pub fn dshape(xi: [f64; 3], h: f64) -> [[f64; 3]; 8] {
    let mut d = [[0.0; 3]; 8];
    for (q, dq) in d.iter_mut().enumerate() {
        let s = sign(q);
        let f = [0, 1, 2].map(|a| 1.0 + s[a] * xi[a]);
        dq[0] = s[0] * f[1] * f[2] / (4.0 * h);
        dq[1] = f[0] * s[1] * f[2] / (4.0 * h);
        dq[2] = f[0] * f[1] * s[2] / (4.0 * h);
    }
    d
}

/// Strain from nodal displacements at `xi` (6 x 24).
pub fn b_at(xi: [f64; 3], h: f64) -> [[f64; 24]; 6] {
    let d = dshape(xi, h);
    let mut b = [[0.0; 24]; 6];
    for q in 0..8 {
        for c in 0..3 {
            for m in 0..3 {
                b[VOIGT[m][c]][3 * q + c] += d[q][m];
            }
        }
    }
    b
}

/// Strain from the internal modes at `xi` (6 x 9). Mode 3 m + c moves
/// component c by 1 - xi_m^2.
pub fn g_at(xi: [f64; 3], h: f64) -> [[f64; 9]; 6] {
    let mut g = [[0.0; 9]; 6];
    for m in 0..3 {
        let d = -4.0 * xi[m] / h;
        for c in 0..3 {
            g[VOIGT[m][c]][3 * m + c] += d;
        }
    }
    g
}

/// Sub-cells per axis over which a cut cell is integrated.
pub const SUB: usize = 4;
pub const NSUB: usize = SUB * SUB * SUB;

/// Sub-cell index of (a, b, c), x fastest.
pub fn sub(a: usize, b: usize, c: usize) -> usize {
    a + SUB * (b + SUB * c)
}

/// Weights of a full cell.
pub const FULL: [f64; NSUB] = [1.0; NSUB];

/// Integrals over one sub-cell, summed with weights to make any cut cell.
#[derive(Clone)]
struct Block {
    kuu: Vec<f64>, // 24 x 24: B^T C B
    kua: Vec<f64>, // 24 x 9:  B^T C G
    kaa: Vec<f64>, // 9 x 9:   G^T C G
    bs: Vec<f64>,  // 6 x 24:  B
    gs: Vec<f64>,  // 6 x 9:   G
    v: f64,
}

/// Everything precomputed for one material at one cell size: element matrices
/// for any filled pattern cost a weighted sum and a 9 x 9 solve.
pub struct Kit {
    c: C6,
    h: f64,
    form: Formulation,
    blocks: Vec<Block>,
}

fn gauss_points(s: usize, h: f64) -> Vec<([f64; 3], f64)> {
    let (q, hw) = (sub_ijk(s), 1.0 / SUB as f64);
    let g = hw / 3f64.sqrt();
    let wt = (h / SUB as f64).powi(3) / 8.0;
    (0..8)
        .map(|p| ([0, 1, 2].map(|a| -1.0 + (2 * q[a] + 1) as f64 * hw + if p >> a & 1 == 1 { g } else { -g }), wt))
        .collect()
}

fn sub_ijk(s: usize) -> [usize; 3] {
    [s % SUB, (s / SUB) % SUB, s / (SUB * SUB)]
}

fn c_times<const N: usize>(c: &C6, b: &[[f64; N]; 6]) -> [[f64; N]; 6] {
    let mut cb = [[0.0; N]; 6];
    for r in 0..6 {
        for s in 0..6 {
            let crs = c[r][s];
            if crs != 0.0 {
                for j in 0..N {
                    cb[r][j] += crs * b[s][j];
                }
            }
        }
    }
    cb
}

impl Kit {
    pub fn new(c: &C6, h: f64, form: Formulation) -> Kit {
        let mut blocks = Vec::with_capacity(NSUB);
        for s in 0..NSUB {
            let mut bl = Block { kuu: vec![0.0; 576], kua: vec![0.0; 216], kaa: vec![0.0; 81], bs: vec![0.0; 144], gs: vec![0.0; 54], v: 0.0 };
            for (xi, wt) in gauss_points(s, h) {
                let b = b_at(xi, h);
                let g = g_at(xi, h);
                let (cb, cg) = (c_times(c, &b), c_times(c, &g));
                bl.v += wt;
                for r in 0..6 {
                    for i in 0..24 {
                        bl.bs[r * 24 + i] += wt * b[r][i];
                        let bri = wt * b[r][i];
                        if bri != 0.0 {
                            for j in 0..24 {
                                bl.kuu[i * 24 + j] += bri * cb[r][j];
                            }
                            for m in 0..9 {
                                bl.kua[i * 9 + m] += bri * cg[r][m];
                            }
                        }
                    }
                    for m in 0..9 {
                        bl.gs[r * 9 + m] += wt * g[r][m];
                        for n in 0..9 {
                            bl.kaa[m * 9 + n] += wt * g[r][m] * cg[r][n];
                        }
                    }
                }
            }
            blocks.push(bl);
        }
        Kit { c: *c, h, form, blocks }
    }

    /// Element matrix integrated over the filled part of the cell: `w[s]` is
    /// the weight (0 to 1) of sub-cell s.
    pub fn build(&self, w: &[f64; NSUB]) -> Element {
        match self.form {
            Formulation::Plain | Formulation::IncompatibleModes => self.build_fast(w),
            _ => self.build_slow(w),
        }
    }

    fn build_fast(&self, w: &[f64; NSUB]) -> Element {
        let mut k = vec![0.0; 576];
        let mut kua = [0.0f64; 216];
        let mut kaa = [0.0f64; 81];
        let mut bs = [0.0f64; 144];
        let mut gs = [0.0f64; 54];
        let mut v = 0.0;
        let im = self.form == Formulation::IncompatibleModes;
        for (bl, &ws) in self.blocks.iter().zip(w) {
            if ws <= 0.0 {
                continue;
            }
            v += ws * bl.v;
            for (o, x) in k.iter_mut().zip(&bl.kuu) {
                *o += ws * x;
            }
            if im {
                for (o, x) in kua.iter_mut().zip(&bl.kua) {
                    *o += ws * x;
                }
                for (o, x) in kaa.iter_mut().zip(&bl.kaa) {
                    *o += ws * x;
                }
                for (o, x) in bs.iter_mut().zip(&bl.bs) {
                    *o += ws * x;
                }
                for (o, x) in gs.iter_mut().zip(&bl.gs) {
                    *o += ws * x;
                }
            }
        }
        assert!(v > 0.0, "element with no filled sub-cell");
        let mut recover = Vec::new();
        let mut gmean = Vec::new();
        if im {
            // Internal strains measured from their mean over the filled part,
            // so that a constant stress does no work on them (patch test).
            let mut gm = [[0.0f64; 9]; 6];
            for r in 0..6 {
                for m in 0..9 {
                    gm[r][m] = gs[r * 9 + m] / v;
                }
            }
            gmean = gm.iter().flat_map(|r| r.iter().copied()).collect();
            let cg = c_times(&self.c, &gm);
            for r in 0..6 {
                for m in 0..9 {
                    for i in 0..24 {
                        kua[i * 9 + m] -= bs[r * 24 + i] * cg[r][m];
                    }
                    for n in 0..9 {
                        kaa[m * 9 + n] -= v * gm[r][m] * cg[r][n];
                    }
                }
            }
            let x = solve_modes(&kaa, &kua);
            recover = vec![0.0; 216];
            for m in 0..9 {
                for j in 0..24 {
                    recover[m * 24 + j] = -x[m][j];
                }
            }
            for i in 0..24 {
                for j in 0..24 {
                    let mut s = 0.0;
                    for m in 0..9 {
                        s += kua[i * 9 + m] * x[m][j];
                    }
                    k[i * 24 + j] -= s;
                }
            }
        }
        symmetrise(&mut k);
        Element { gmean, k, recover }
    }

    /// Direct integration for the formulations whose strain depends on the
    /// element mean in a way that does not split over sub-cells.
    fn build_slow(&self, w: &[f64; NSUB]) -> Element {
        let (c, h) = (&self.c, self.h);
        let mut pts: Vec<([f64; 3], f64)> = Vec::new();
        for (s, &ws) in w.iter().enumerate() {
            if ws > 0.0 {
                pts.extend(gauss_points(s, h).into_iter().map(|(xi, wt)| (xi, wt * ws)));
            }
        }
        let vol: f64 = pts.iter().map(|p| p.1).sum();
        assert!(vol > 0.0, "element with no filled sub-cell");
        let mut bmean = [[0.0; 24]; 6];
        for &(xi, wt) in &pts {
            let b = b_at(xi, h);
            for r in 0..6 {
                for j in 0..24 {
                    bmean[r][j] += b[r][j] * wt / vol;
                }
            }
        }
        let mut k = vec![0.0; 576];
        for &(xi, wt) in &pts {
            let mut b = b_at(xi, h);
            match self.form {
                Formulation::BBar => {
                    for j in 0..24 {
                        let tr = (b[0][j] + b[1][j] + b[2][j]) / 3.0;
                        let trm = (bmean[0][j] + bmean[1][j] + bmean[2][j]) / 3.0;
                        for row in b.iter_mut().take(3) {
                            row[j] += trm - tr;
                        }
                    }
                }
                Formulation::AssumedShear => b[3..6].copy_from_slice(&bmean[3..6]),
                _ => {}
            }
            let cb = c_times(c, &b);
            for i in 0..24 {
                for r in 0..6 {
                    let bri = b[r][i] * wt;
                    if bri != 0.0 {
                        for j in 0..24 {
                            k[i * 24 + j] += bri * cb[r][j];
                        }
                    }
                }
            }
        }
        symmetrise(&mut k);
        Element { gmean: Vec::new(), k, recover: Vec::new() }
    }
}

/// X of kaa X = kua^T (9 x 24). kaa is symmetric and positive on the modes
/// the filled part can feel: it is factored as L L^T with the modes scaled to
/// a unit diagonal. A mode the filled part cannot feel (pivot below 1e-10 of
/// its own diagonal) is left out: its row of X is zero.
fn solve_modes(kaa: &[f64; 81], kua: &[f64; 216]) -> [[f64; 24]; 9] {
    let mut d = [0.0f64; 9];
    for m in 0..9 {
        d[m] = if kaa[m * 10] > 0.0 { 1.0 / kaa[m * 10].sqrt() } else { 0.0 };
    }
    let mut l = [[0.0f64; 9]; 9];
    let mut live = [false; 9];
    for j in 0..9 {
        let mut p = kaa[j * 10] * d[j] * d[j];
        for k in 0..j {
            p -= l[j][k] * l[j][k];
        }
        if d[j] == 0.0 || p <= 1e-10 {
            continue;
        }
        live[j] = true;
        l[j][j] = p.sqrt();
        for i in j + 1..9 {
            let mut v = kaa[i * 9 + j] * d[i] * d[j];
            for k in 0..j {
                v -= l[i][k] * l[j][k];
            }
            l[i][j] = v / l[j][j];
        }
    }
    let mut x = [[0.0; 24]; 9];
    for col in 0..24 {
        let mut y = [0.0f64; 9];
        for i in 0..9 {
            if !live[i] {
                continue;
            }
            let mut v = kua[col * 9 + i] * d[i];
            for k in 0..i {
                v -= l[i][k] * y[k];
            }
            y[i] = v / l[i][i];
        }
        for i in (0..9).rev() {
            if !live[i] {
                y[i] = 0.0;
                continue;
            }
            let mut v = y[i];
            for k in i + 1..9 {
                v -= l[k][i] * y[k];
            }
            y[i] = v / l[i][i];
        }
        for i in 0..9 {
            x[i][col] = y[i] * d[i];
        }
    }
    x
}

fn symmetrise(k: &mut [f64]) {
    for i in 0..24 {
        for j in i + 1..24 {
            let m = 0.5 * (k[i * 24 + j] + k[j * 24 + i]);
            k[i * 24 + j] = m;
            k[j * 24 + i] = m;
        }
    }
}

impl Element {
    /// Strain (xx yy zz yz xz xy) at natural coordinates `xi` of a cell of
    /// edge `h` with nodal movements `ue`, internal modes included.
    pub fn strain(&self, xi: [f64; 3], h: f64, ue: &[f64; 24]) -> [f64; 6] {
        strain_with(&self.recover, &self.gmean, &b_at(xi, h), &g_at(xi, h), ue)
    }
}

/// Strain from B and G at a point; `recover` (9 x 24) and `gmean` (6 x 9) may be empty.
pub fn strain_with(recover: &[f64], gmean: &[f64], b: &[[f64; 24]; 6], g: &[[f64; 9]; 6], ue: &[f64; 24]) -> [f64; 6] {
    let mut e = [0.0; 6];
    for r in 0..6 {
        for j in 0..24 {
            e[r] += b[r][j] * ue[j];
        }
    }
    if recover.len() == 216 {
        let mut alpha = [0.0f64; 9];
        for (m, a) in alpha.iter_mut().enumerate() {
            for j in 0..24 {
                *a += recover[m * 24 + j] * ue[j];
            }
        }
        for r in 0..6 {
            for m in 0..9 {
                let mean = if gmean.len() == 54 { gmean[r * 9 + m] } else { 0.0 };
                e[r] += (g[r][m] - mean) * alpha[m];
            }
        }
    }
    e
}

/// One full-cell element (tests and small uses).
pub fn element(c: &C6, h: f64, form: Formulation) -> Element {
    Kit::new(c, h, form).build(&FULL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material::{isotropic, rot_y, rotate, transverse};

    fn mulv(k: &[f64], u: &[f64; 24]) -> [f64; 24] {
        let mut f = [0.0; 24];
        for i in 0..24 {
            for j in 0..24 {
                f[i] += k[i * 24 + j] * u[j];
            }
        }
        f
    }

    /// Nodal values of the linear field u = a + m x on a cube of edge h.
    fn linear(h: f64, a: [f64; 3], m: [[f64; 3]; 3]) -> [f64; 24] {
        let mut u = [0.0; 24];
        for q in 0..8 {
            let x = sign(q).map(|s| 0.5 * h * s);
            for c in 0..3 {
                u[3 * q + c] = a[c] + m[c][0] * x[0] + m[c][1] * x[1] + m[c][2] * x[2];
            }
        }
        u
    }

    /// Full, lower half, one corner sub-cell, a ragged mix.
    fn patterns() -> Vec<[f64; NSUB]> {
        let mut half = [0.0; NSUB];
        let mut corner = [0.0; NSUB];
        let mut ragged = [0.0; NSUB];
        for s in 0..NSUB {
            if s < NSUB / 2 {
                half[s] = 1.0;
            }
            ragged[s] = ((s * 7) % 5) as f64 / 4.0;
        }
        corner[0] = 1.0;
        vec![FULL, half, corner, ragged]
    }

    /// Review finding 5: a valid cut pattern must not panic in the condensation.
    #[test]
    fn two_far_sub_cells_condense() {
        let mut w = [0.0; NSUB];
        w[sub(1, 3, 0)] = 1.0;
        w[sub(2, 0, 0)] = 1.0;
        for film in [0.0, 1e-6] {
            let wf: [f64; NSUB] = w.map(|x: f64| x.max(film));
            for c in [isotropic(1000.0, 0.0), isotropic(1000.0, 0.3), rotate(&transverse(2000.0, 1200.0, 0.35, 0.3, 600.0), &rot_y(30.0))] {
                let e = Kit::new(&c, 1.0, Formulation::IncompatibleModes).build(&wf);
                // Positive energy for a stretch, none for a rigid motion.
                let u = linear(1.0, [0.0; 3], [[1e-3, 0.0, 0.0], [0.0; 3], [0.0; 3]]);
                let f = mulv(&e.k, &u);
                let en: f64 = (0..24).map(|i| f[i] * u[i]).sum();
                assert!(en > 0.0 && en.is_finite());
                let rigid = linear(1.0, [1.0, 2.0, 3.0], [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0; 3]]);
                assert!(mulv(&e.k, &rigid).iter().all(|x| x.abs() < 1e-8 * e.k[0].abs().max(1.0)));
            }
        }
    }

    /// Review finding 6: the recovered strain field is the one the stiffness
    /// was integrated with: its energy over the filled part equals u.K u.
    #[test]
    fn recovered_strain_carries_the_element_energy() {
        let c = rotate(&transverse(2000.0, 1200.0, 0.35, 0.3, 600.0), &rot_y(30.0));
        let h = 0.7;
        for w in &patterns() {
            let e = Kit::new(&c, h, Formulation::IncompatibleModes).build(w);
            let mut u = [0.0; 24];
            for (i, x) in u.iter_mut().enumerate() {
                *x = (((i * 37 + 11) % 17) as f64 - 8.0) * 1e-3;
            }
            let f = mulv(&e.k, &u);
            let want: f64 = (0..24).map(|i| f[i] * u[i]).sum();
            let (mut got, mut raw) = (0.0, 0.0);
            for s in 0..NSUB {
                for (xi, wt) in gauss_points(s, h) {
                    let eps = e.strain(xi, h, &u);
                    let sig = crate::material::stress(&c, &eps);
                    got += w[s] * wt * (0..6).map(|r| eps[r] * sig[r]).sum::<f64>();
                    // The spike's recovery: internal strains not measured from their mean.
                    let eps = strain_with(&e.recover, &[], &b_at(xi, h), &g_at(xi, h), &u);
                    let sig = crate::material::stress(&c, &eps);
                    raw += w[s] * wt * (0..6).map(|r| eps[r] * sig[r]).sum::<f64>();
                }
            }
            assert!((got / want - 1.0).abs() < 1e-9, "energy {got} against {want}");
            if *w != FULL {
                assert!((raw / want - 1.0).abs() > 1e-4, "without the mean the field should differ: {raw} against {want}");
            }
        }
    }

    #[test]
    fn rigid_motion_costs_nothing() {
        let c = rotate(&transverse(2000.0, 1200.0, 0.35, 0.3, 600.0), &rot_y(30.0));
        for form in FORMS {
            for w in &patterns() {
                let e = Kit::new(&c, 0.7, form).build(w);
                let scale = e.k[0].abs();
                let moves = [
                    linear(0.7, [1.0, 2.0, -3.0], [[0.0; 3]; 3]),
                    linear(0.7, [0.0; 3], [[0.0, -1.0, 0.5], [1.0, 0.0, -2.0], [-0.5, 2.0, 0.0]]),
                ];
                for u in &moves {
                    for f in mulv(&e.k, u) {
                        assert!(f.abs() < 1e-9 * scale.max(1.0), "{form:?} {w:?} {f}");
                    }
                }
            }
        }
    }

    /// Patch test at element level: for a constant strain every formulation
    /// gives the nodal forces of the plain one, on every filled pattern.
    #[test]
    fn constant_strain_is_exact() {
        let c = rotate(&transverse(2000.0, 1200.0, 0.35, 0.3, 600.0), &rot_y(30.0));
        let u = linear(0.7, [0.0; 3], [[0.3, 0.1, -0.2], [0.4, -0.5, 0.6], [0.0, 0.2, 0.7]]);
        for w in &patterns() {
            let reference = mulv(&Kit::new(&c, 0.7, Formulation::Plain).build(w).k, &u);
            for form in FORMS {
                let e = Kit::new(&c, 0.7, form).build(w);
                let f = mulv(&e.k, &u);
                for i in 0..24 {
                    assert!((f[i] - reference[i]).abs() < 1e-9 * e.k[0], "{form:?} {w:?}");
                }
                if !e.recover.is_empty() {
                    for m in 0..9 {
                        let a: f64 = (0..24).map(|j| e.recover[m * 24 + j] * u[j]).sum();
                        assert!(a.abs() < 1e-10, "internal mode moved by constant strain");
                    }
                }
            }
        }
    }

    /// Pure bending of one cube: incompatible modes give the exact energy,
    /// the plain element is too stiff.
    #[test]
    fn bending_energy() {
        let (e_mod, nu, h) = (1000.0, 0.3, 1.0);
        let c = isotropic(e_mod, nu);
        // u_x = x z bends about y with unit curvature; u_y = -nu y z lets the
        // section contract. The rest of the exact field is in the internal modes.
        let mut u = [0.0; 24];
        for q in 0..8 {
            let x = sign(q).map(|s| 0.5 * h * s);
            u[3 * q] = x[0] * x[2];
            u[3 * q + 1] = -nu * x[1] * x[2];
        }
        let energy = |form| {
            let k = element(&c, h, form).k;
            let f = mulv(&k, &u);
            0.5 * (0..24).map(|i| f[i] * u[i]).sum::<f64>()
        };
        let exact = 0.5 * e_mod * h.powi(4) / 12.0;
        assert!((energy(Formulation::IncompatibleModes) / exact - 1.0).abs() < 1e-9);
        assert!(energy(Formulation::Plain) / exact > 1.3);
    }
}
