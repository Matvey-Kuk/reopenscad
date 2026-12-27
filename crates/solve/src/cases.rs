//! Measurement cases of the T0 spike, shared by the tests and the `t0` bench.
//! Lengths in cells unless stated (h = 1), E = 2000, nu = 0.35.
use crate::element::Formulation;
use crate::grid::Grid;
use crate::material::{isotropic, rot_y, rotate, transverse, Rot};
use crate::model::{Boundary, Model, Precond, Solution, SolveOpts};
use crate::multigrid::MgOpts;
use crate::stress::{cell_stress, node_stress};

pub const E: f64 = 2000.0;
pub const NU: f64 = 0.35;

/// Options for accuracy cases: tight tolerance so only discretisation error shows.
pub fn accurate() -> SolveOpts {
    SolveOpts { precond: Precond::Mg(MgOpts::default()), tol: 1e-9, max_iter: 2000, ..SolveOpts::default() }
}

pub fn percent(value: f64, exact: f64) -> f64 {
    100.0 * (value / exact - 1.0)
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Timoshenko shear coefficient of a rectangle.
pub fn kappa(nu: f64) -> f64 {
    10.0 * (1.0 + nu) / (12.0 + 11.0 * nu)
}

/// Work-conjugate deflection (2 U / F, F = 1) of a beam from its shear force
/// diagram: bending plus shear energy, by fine quadrature.
fn beam_deflection(l: f64, shear: &dyn Fn(f64) -> f64, moment0: f64, ei: f64, kga: f64) -> f64 {
    let n = 200_000;
    let dx = l / n as f64;
    let (mut m, mut u) = (moment0, 0.0);
    for i in 0..n {
        let v = shear((i as f64 + 0.5) * dx);
        let m_mid = m + 0.5 * v * dx;
        u += (m_mid * m_mid / ei + v * v / kga) * dx;
        m += v * dx;
    }
    u
}

pub struct BeamOut {
    pub defl: f64,
    /// Timoshenko, same load distribution.
    pub exact: f64,
    /// Bending stress at the surface, mid-span: nodal value, top cell-centre value, beam theory.
    pub sig_node: f64,
    pub sig_cell: f64,
    pub sig_exact: f64,
    pub sol: Solution,
}

/// Grid-aligned cantilever, `n` cells through the square section, length
/// 10 n, held on x = 0, uniform shear traction on the end face.
pub fn cantilever(n: usize, form: Formulation, o: &SolveOpts) -> BeamOut {
    let h = 1.0 / n as f64;
    let (l, t) = (10.0f64, 1.0f64);
    let grid = Grid::new([10 * n, n, n], h, [0.0; 3]);
    let mut m = Model::new(grid, form);
    let mat = m.material(isotropic(E, NU));
    for c in 0..grid.cells() {
        m.solid(c, mat, 1.0);
    }
    m.fix_where(|_, q| if q[0] == 0 { 7 } else { 0 });
    m.traction(0, true, [0.0, 0.0, -1.0 / (t * t)]);
    let sol = m.solve(o);
    let defl = dot(&m.f, &sol.u);
    let (i_sec, area, g) = (t.powi(4) / 12.0, t * t, E / (2.0 * (1.0 + NU)));
    let exact = l.powi(3) / (3.0 * E * i_sec) + l / (kappa(NU) * g * area);
    // Bending stress at mid-span, top surface.
    let sig_exact = (l / 2.0) * (t / 2.0) / i_sec;
    let ns = node_stress(&m, &sol.u, 0.0);
    let cs = cell_stress(&m, &sol.u);
    let (mut sn, mut sc) = (0.0, 0.0);
    for j in 0..=n {
        sn += ns[grid.node(5 * n, j, n)][0] / (n + 1) as f64;
    }
    for j in 0..n {
        sc += 0.5 * (cs[grid.cell(5 * n - 1, j, n - 1)][0] + cs[grid.cell(5 * n, j, n - 1)][0]) / n as f64;
    }
    BeamOut { defl, exact, sig_node: sn, sig_cell: sc, sig_exact, sol }
}

/// Grid-aligned cantilever whose thickness is not a whole number of cells:
/// `t` cells thick starting `z0` above a grid plane, 4 cells wide, 10 t long.
/// Load: body force in the last cell layer. Tests the cut-cell treatment alone.
pub fn cut_cantilever(t: f64, z0: f64, bnd: Boundary, form: Formulation, o: &SolveOpts) -> BeamOut {
    let l = (10.0 * t).round();
    let (b, nz) = (4.0, (z0 + t).ceil() as usize);
    let grid = Grid::new([l as usize, 4, nz], 1.0, [0.0; 3]);
    let mut m = Model::new(grid, form);
    let mat = m.material(isotropic(E, NU));
    let inside = move |p: [f64; 3]| p[2] > z0 && p[2] < z0 + t;
    m.fill_implicit(mat, &inside, bnd);
    m.fix_where(|_, q| if q[0] == 0 { 7 } else { 0 });
    let mut f = m.body_force(&|p| if inside(p) && p[0] > l - 1.0 { [0.0, 0.0, -1.0] } else { [0.0; 3] }, 4);
    let total: f64 = f.chunks_exact(3).map(|d| -d[2]).sum();
    f.iter_mut().for_each(|x| *x /= total);
    m.f = f;
    let sol = m.solve(o);
    let defl = dot(&m.f, &sol.u);
    let (ei, kga) = (E * b * t.powi(3) / 12.0, kappa(NU) * E / (2.0 * (1.0 + NU)) * b * t);
    // Shear force from the free end inwards: 1 outside the load zone.
    let exact = beam_deflection(l, &|s| if s < 1.0 { s } else { 1.0 }, 0.0, ei, kga);
    BeamOut { defl, exact, sig_node: 0.0, sig_cell: 0.0, sig_exact: 0.0, sol }
}

/// Shift that puts the faces of an aligned `bend3` beam on grid planes.
pub fn aligned_shift(n: f64) -> [f64; 3] {
    let f = (0.5 * n).fract();
    [0.0, f, f]
}

/// Free beam in three-point bending by body forces: square section `n` cells,
/// length 12 n, turned by `angle` degrees about y and moved by `shift` cells.
/// No clamp, so the only grid effect is the body's surface. `ghost` > 0 adds
/// a film of that stiffness around the body.
pub fn bend3(n: f64, angle: f64, shift: [f64; 3], bnd: Boundary, form: Formulation, ghost: f64, o: &SolveOpts) -> BeamOut {
    let (l, a) = (12.0 * n, n);
    let he = [0.5 * l, 0.5 * n, 0.5 * n];
    let r: Rot = rot_y(angle);
    let dims = [0, 1, 2].map(|i| {
        let ext: f64 = (0..3).map(|j| r[i][j].abs() * he[j]).sum();
        2 * (ext.ceil() as usize + 2)
    });
    let origin = [0, 1, 2].map(|i| -((dims[i] / 2) as f64) - shift[i]);
    let grid = Grid::new(dims, 1.0, origin);
    let local = move |p: [f64; 3]| [0, 1, 2].map(|j| r[0][j] * p[0] + r[1][j] * p[1] + r[2][j] * p[2]);
    let inside = move |p: [f64; 3]| {
        let q = local(p);
        q[0].abs() < he[0] && q[1].abs() < he[1] && q[2].abs() < he[2]
    };
    let mut m = Model::new(grid, form);
    let mat = m.material(isotropic(E, NU));
    m.fill_implicit(mat, &inside, bnd);
    let dir = [r[0][2], r[1][2], r[2][2]];
    let zone = |lo: f64, hi: f64, amount: f64, out: &mut Vec<f64>| {
        let f = m.body_force(
            &|p| {
                let q = local(p);
                if inside(p) && q[0] > lo && q[0] < hi {
                    dir
                } else {
                    [0.0; 3]
                }
            },
            4,
        );
        let total: f64 = f.chunks_exact(3).map(|d| d[0] * dir[0] + d[1] * dir[1] + d[2] * dir[2]).sum();
        for (x, y) in out.iter_mut().zip(&f) {
            *x += amount * y / total;
        }
    };
    let mut f = vec![0.0; 3 * grid.nodes()];
    zone(-0.5 * a, 0.5 * a, -1.0, &mut f);
    zone(-he[0], -he[0] + a, 0.5, &mut f);
    zone(he[0] - a, he[0], 0.5, &mut f);
    m.equilibrate(&mut f);
    m.f = f;
    if ghost > 0.0 {
        m.ghost(mat, ghost);
    }
    m.pin_rigid();
    let sol = m.solve(o);
    let defl = dot(&m.f, &sol.u);
    let (ei, kga) = (E * n.powi(4) / 12.0, kappa(NU) * E / (2.0 * (1.0 + NU)) * n * n);
    let shear = |x: f64| {
        let end1 = 0.5 * (x.min(a) / a);
        let mid = -((x - 0.5 * (l - a)).clamp(0.0, a) / a);
        let end2 = 0.5 * ((x - (l - a)).clamp(0.0, a) / a);
        end1 + mid + end2
    };
    let exact = beam_deflection(l, &shear, 0.0, ei, kga);
    BeamOut { defl, exact, sig_node: 0.0, sig_cell: 0.0, sig_exact: 0.0, sol }
}

/// Free bar pulled by end tractions, transversely isotropic with its axis at
/// `angle` degrees from the load. Returns (stretch, exact, solution).
pub fn bar(angle: f64, form: Formulation, o: &SolveOpts) -> (f64, f64, Solution) {
    let (ep, ez, nup, nupz) = (2000.0, 1200.0, 0.35, 0.30);
    let gz = 0.85 * ep / (2.0 * (1.0 + nup));
    let (s, c) = angle.to_radians().sin_cos();
    // Material z along (c, 0, s); x and y complete a right-handed frame.
    let r: Rot = [[s, 0.0, c], [0.0, 1.0, 0.0], [-c, 0.0, s]];
    let grid = Grid::new([16, 4, 4], 1.0, [0.0; 3]);
    let mut m = Model::new(grid, form);
    let mat = m.material(rotate(&transverse(ep, ez, nup, nupz, gz), &r));
    for cell in 0..grid.cells() {
        m.solid(cell, mat, 1.0);
    }
    m.traction(0, true, [1.0, 0.0, 0.0]);
    m.traction(0, false, [-1.0, 0.0, 0.0]);
    m.pin_rigid();
    let sol = m.solve(o);
    let (mut hi, mut lo) = (0.0, 0.0);
    for k in 0..=4 {
        for j in 0..=4 {
            hi += sol.u[3 * grid.node(16, j, k)] / 25.0;
            lo += sol.u[3 * grid.node(0, j, k)] / 25.0;
        }
    }
    let inv_e = c.powi(4) / ez + s.powi(4) / ep + (1.0 / gz - 2.0 * nupz / ep) * s * s * c * c;
    (hi - lo, 16.0 * inv_e, sol)
}

pub struct HoleOut {
    /// Largest sigma_xx / applied: over cell centres of cells at least half
    /// filled; over nodes, from cells at least half filled; over nodes, from all cells.
    pub kt_cell: f64,
    pub kt_node: f64,
    pub kt_node_all: f64,
    pub exact: f64,
    pub sol: Solution,
}

/// Quarter of a strip with a central hole (diameter / width = 0.2), pulled
/// along x; `nr` cells across the hole radius, one cell thick.
pub fn hole(nr: usize, bnd: Boundary, form: Formulation, o: &SolveOpts) -> HoleOut {
    let rad = nr as f64;
    let grid = Grid::new([10 * nr, 5 * nr, 1], 1.0, [0.0; 3]);
    let mut m = Model::new(grid, form);
    let mat = m.material(isotropic(E, NU));
    m.fill_implicit(mat, &|p| p[0] * p[0] + p[1] * p[1] > rad * rad, bnd);
    m.fix_where(|_, q| (q[0] == 0) as u8 | ((q[1] == 0) as u8) << 1 | ((q[2] == 0) as u8) << 2);
    m.traction(0, true, [1.0, 0.0, 0.0]);
    let sol = m.solve(o);
    let cs = cell_stress(&m, &sol.u);
    let peak = |min_fill: f64| node_stress(&m, &sol.u, min_fill).iter().map(|s| s[0]).fold(0.0, f64::max);
    let (kt_node, kt_node_all) = (peak(0.5), peak(0.0));
    let mut kt_cell = 0.0f64;
    for c in 0..grid.cells() {
        if m.fill[c] >= 0.5 {
            kt_cell = kt_cell.max(cs[c][0]);
        }
    }
    // Howland's strip solution as fitted by Peterson, on the gross section.
    let d = 0.8f64;
    let exact = (2.0 + 0.284 * d - 0.6 * d * d + 1.32 * d * d * d) / d;
    HoleOut { kt_cell, kt_node, kt_node_all, exact, sol }
}

/// Square plate, all four edges clamped, uniform pressure. `nt` cells thick,
/// side = `ratio` x thickness. Returns (centre deflection, thin-plate value, solution).
pub fn plate(nt: usize, ratio: usize, form: Formulation, o: &SolveOpts) -> (f64, f64, Solution) {
    let n = nt * ratio;
    let grid = Grid::new([n, n, nt], 1.0, [0.0; 3]);
    let mut m = Model::new(grid, form);
    let mat = m.material(isotropic(E, NU));
    for c in 0..grid.cells() {
        m.solid(c, mat, 1.0);
    }
    m.fix_where(|_, q| if q[0] == 0 || q[0] == n || q[1] == 0 || q[1] == n { 7 } else { 0 });
    m.traction(2, true, [0.0, 0.0, -1.0]);
    let sol = m.solve(o);
    let mut w = 0.0;
    for k in 0..=nt {
        w -= sol.u[3 * grid.node(n / 2, n / 2, k) + 2] / (nt + 1) as f64;
    }
    let (a, t) = (n as f64, nt as f64);
    let d = E * t.powi(3) / (12.0 * (1.0 - NU * NU));
    (w, 0.00126 * a.powi(4) / d, sol)
}

/// Bodies for the solver scaling runs.
#[derive(Clone, Copy, Debug)]
pub enum Body {
    /// Solid cube of `n`^3 cells, held on x = 0, sheared on the far face.
    Block(usize),
    /// `n` x `n` x 3 plate, edges clamped, pressure.
    Plate(usize),
    /// Hollow box of `n`^3 outer cells with walls 3 cells thick, held on z = 0, pushed sideways on top.
    Shell(usize),
    /// Cube of bars (3 cells thick, period 8) at stiffness 1 in a filler at `contrast`.
    Lattice(usize, f64),
    /// Cube with a different stiffness in every cell, log-uniform down to `contrast`.
    Noise(usize, f64),
}

pub fn scaling_model(body: Body, form: Formulation) -> Model {
    let n = match body {
        Body::Block(n) | Body::Plate(n) | Body::Shell(n) | Body::Lattice(n, _) | Body::Noise(n, _) => n,
    };
    let dims = if let Body::Plate(_) = body { [n, n, 3] } else { [n, n, n] };
    let grid = Grid::new(dims, 1.0, [0.0; 3]);
    let mut m = Model::new(grid, form);
    let mat = m.material(isotropic(E, NU));
    for c in 0..grid.cells() {
        let q = grid.cell_ijk(c);
        match body {
            Body::Block(_) | Body::Plate(_) => m.solid(c, mat, 1.0),
            Body::Shell(_) => {
                if q.iter().any(|x| *x < 3 || *x >= n - 3) {
                    m.solid(c, mat, 1.0)
                }
            }
            Body::Lattice(_, contrast) => {
                let bars = q.iter().filter(|x| **x % 8 < 3).count();
                m.solid(c, mat, if bars >= 2 { 1.0 } else { contrast })
            }
            Body::Noise(_, contrast) => {
                let r = ((c as u64).wrapping_mul(0x9E3779B97F4A7C15) >> 40) as f64 / (1u64 << 24) as f64;
                m.solid(c, mat, (contrast.ln() * r).exp())
            }
        }
    }
    match body {
        Body::Plate(_) => {
            m.fix_where(|_, q| if q[0] == 0 || q[0] == n || q[1] == 0 || q[1] == n { 7 } else { 0 });
            m.traction(2, true, [0.0, 0.0, -1.0]);
        }
        Body::Shell(_) => {
            m.fix_where(|_, q| if q[2] == 0 { 7 } else { 0 });
            m.traction(2, true, [1.0, 0.0, 0.0]);
        }
        _ => {
            m.fix_where(|_, q| if q[0] == 0 { 7 } else { 0 });
            m.traction(0, true, [0.0, 0.0, -1.0]);
        }
    }
    m
}
