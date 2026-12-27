//! The measurement cases of the spike. Tests pin small versions; the `tb`
//! binary prints them as tables.
use crate::boundary::{Builder, TAG_BC, TAG_FLUID, TAG_WALL};
use crate::collide::Model;
use crate::lattice::{Bc, Lattice, GHOST};
use crate::par::Par;
use crate::real::Real;
use crate::sim::Flow;
use std::time::Instant;

/// The collision model the spike settled on.
pub const DEFAULT: Model = Model::Rr3b;

/// Body tag used for the obstacle or duct in the cases.
pub const BODY: u16 = 2;

/// Sum of the x velocity over the fluid cells of plane x = i (interior index).
pub fn plane_flow<R: Real>(lat: &Lattice<R>, i: usize) -> f64 {
    let mut q = 0.0;
    for k in 0..lat.n[2] {
        for j in 0..lat.n[1] {
            let c = lat.cell(i, j, k);
            if lat.kind[c] < GHOST {
                q += lat.macro_at(c)[1];
            }
        }
    }
    q
}

/// Sum of density x x velocity over the fluid cells of plane x = i.
pub fn plane_mass_flow<R: Real>(lat: &Lattice<R>, i: usize) -> f64 {
    let mut q = 0.0;
    for k in 0..lat.n[2] {
        for j in 0..lat.n[1] {
            let c = lat.cell(i, j, k);
            if lat.kind[c] < GHOST {
                let m = lat.macro_at(c);
                q += m[0] * m[1];
            }
        }
    }
    q
}

/// Mean density difference over the fluid cells of plane x = i.
pub fn plane_drho<R: Real>(lat: &Lattice<R>, i: usize) -> f64 {
    let (mut s, mut n) = (0.0, 0);
    for k in 0..lat.n[2] {
        for j in 0..lat.n[1] {
            let c = lat.cell(i, j, k);
            if lat.kind[c] < GHOST {
                s += lat.drho_at(c);
                n += 1;
            }
        }
    }
    s / n.max(1) as f64
}

/// Flow rate factor of a square duct: Q = K a^4 G / mu.
pub fn square_duct_k() -> f64 {
    let mut s = 0.0;
    let mut n = 1.0f64;
    while n < 400.0 {
        s += (n * std::f64::consts::PI / 2.0).tanh() / n.powi(5);
        n += 2.0;
    }
    (1.0 - 192.0 / std::f64::consts::PI.powi(5) * s) / 12.0
}

#[derive(Clone, Copy, Debug)]
pub struct Measured {
    pub value: f64,
    pub exact: f64,
    pub steps: usize,
    pub secs: f64,
    pub cells: usize,
}

impl Measured {
    pub fn err_pct(&self) -> f64 {
        100.0 * (self.value / self.exact - 1.0)
    }
}

/// Square duct of side `a` cells driven by a body force, turned by `roll`
/// degrees about its axis. Value: flow rate.
pub fn square_duct<R: Real>(a: f64, roll: f64, model: Model, tau: f64, bouzidi: bool, par: &Par) -> Measured {
    square_duct_fix::<R>(a, roll, model, tau, bouzidi, true, par)
}

/// As `square_duct`, with the mass correction of interpolated walls on or off.
pub fn square_duct_fix<R: Real>(a: f64, roll: f64, model: Model, tau: f64, bouzidi: bool, mass_fix: bool, par: &Par) -> Measured {
    let (sn, cs) = roll.to_radians().sin_cos();
    let m = (a * (sn.abs() + cs.abs())).ceil() as usize + 4;
    let mid = (m as f64 - 1.0) / 2.0 + if roll == 0.0 && (a as usize) % 2 != m % 2 { 0.5 } else { 0.0 };
    let mut b = Builder::new([4, m, m], [true, false, false]);
    b.bouzidi = bouzidi;
    b.solid_fn(BODY, |p| {
        let (y, z) = (p[1] - mid, p[2] - mid);
        let (yr, zr) = (cs * y + sn * z, -sn * y + cs * z);
        0.5 * a - yr.abs().max(zr.abs())
    });
    let cells = b.air_cells();
    let mut f = Flow::<R>::new(b.build(), model, tau, 0.0);
    f.lat.mass_fix = mass_fix;
    let nu = f.nu();
    // Peak speed about 0.02 whatever the size.
    let g = 0.02 * nu / (0.0737 * a * a);
    f.lat.gforce = [g, 0.0, 0.0];
    let steps = (0.7 * a * a / nu) as usize;
    let t = Instant::now();
    f.run(steps, par);
    Measured { value: plane_flow(&f.lat, 1), exact: square_duct_k() * a.powi(4) * g / nu, steps, secs: t.elapsed().as_secs_f64(), cells }
}

/// Turbulent flow in a straight square duct `n` cells wide (periodic,
/// `4 n` long), started at the bulk speed 0.06 with a disturbance and
/// driven by the pressure gradient that the Blasius friction factor
/// `0.316 Re^-1/4` asks for at that speed. Returns (friction factor
/// measured / Blasius, bulk speed reached / 0.06, steps). `cs` is the
/// Smagorinsky constant (0 turns the eddy viscosity and the wall law off).
pub fn turbulent_duct(n: usize, re: f64, cs: f64, wall_law: bool, par: &Par) -> (f64, f64, usize) {
    let b = Builder::new([4 * n, n, n], [true, false, false]);
    let u0 = 0.06;
    let nu = u0 * n as f64 / re;
    let mut f = Flow::<f32>::new(b.build(), DEFAULT, 0.5 + 3.0 * nu, cs);
    f.lat.wall_law = wall_law;
    if wall_law && cs > 0.0 {
        f.lat.set_mixing(cs);
    }
    let blasius = 0.316 / re.powf(0.25);
    let g = blasius * u0 * u0 / (2.0 * n as f64);
    f.lat.gforce = [g, 0.0, 0.0];
    let k = std::f64::consts::TAU / n as f64;
    f.lat.init(|p| {
        let (x, y, z) = (p[0] as f64 + 0.5, p[1] as f64 + 0.5, p[2] as f64 + 0.5);
        let a = 0.15 * u0;
        (0.0, [u0 + a * (k * y).sin() * (0.5 * k * x).cos(), a * (0.5 * k * x).sin() * (k * z).cos(), a * (0.25 * k * x).cos() * (k * y).sin()])
    });
    let u_tau = u0 * (blasius / 8.0).sqrt();
    let steps = (12.0 * n as f64 / u_tau) as usize;
    let (mut sum, mut cnt) = (0.0, 0usize);
    for s in 0..steps {
        f.step(par);
        if s > steps * 2 / 3 && s % 50 == 0 {
            sum += plane_flow(&f.lat, 1) / (n * n) as f64;
            cnt += 1;
        }
    }
    let u = sum / cnt.max(1) as f64;
    (2.0 * n as f64 * g / (u * u) / blasius, u / u0, steps)
}

/// Couette flow between a resting and a moving plate, `h` cells apart.
/// Returns (largest profile error / U, wall shear measured / exact).
pub fn couette<R: Real>(h: usize, model: Model, tau: f64, par: &Par) -> (f64, f64) {
    let mut b = Builder::new([4, h, 1], [true, false, true]);
    let u0 = 0.05;
    let lid = b.add_bc(Bc::Velocity([u0, 0.0, 0.0]));
    b.set_face(1, true, lid);
    let mut f = Flow::<R>::new(b.build(), model, tau, 0.0);
    let nu = f.nu();
    f.run((4.0 * (h * h) as f64 / nu) as usize, par);
    let mut err: f64 = 0.0;
    for j in 0..h {
        let u = f.lat.macro_at(f.lat.cell(1, j, 0))[1];
        err = err.max((u - u0 * (j as f64 + 0.5) / h as f64).abs() / u0);
    }
    let shear = f.lat.body_force(TAG_WALL)[0] / 4.0;
    (err, shear / (nu * u0 / h as f64))
}

/// Ghia, Ghia and Shin (1982), u on the vertical centreline of the cavity.
/// y positions, then u / U for Re = 100, 400, 1000.
pub const GHIA_Y: [f64; 15] = [0.9766, 0.9688, 0.9609, 0.9531, 0.8516, 0.7344, 0.6172, 0.5, 0.4531, 0.2813, 0.1719, 0.1016, 0.0703, 0.0625, 0.0547];
pub const GHIA_U: [[f64; 15]; 3] = [
    [0.84123, 0.78871, 0.73722, 0.68717, 0.23151, 0.00332, -0.13641, -0.20581, -0.21090, -0.15662, -0.10150, -0.06434, -0.04775, -0.04192, -0.03717],
    [0.75837, 0.68439, 0.61756, 0.55892, 0.29093, 0.16256, 0.02135, -0.11477, -0.17119, -0.32726, -0.24299, -0.14612, -0.10338, -0.09266, -0.08186],
    [0.65928, 0.57492, 0.51117, 0.46604, 0.33304, 0.18719, 0.05702, -0.06080, -0.10648, -0.27805, -0.38289, -0.29730, -0.22220, -0.20196, -0.18109],
];
/// Extremes of v on the horizontal centreline: (v max, v min) / U.
pub const GHIA_V: [[f64; 2]; 3] = [[0.17527, -0.24533], [0.30203, -0.44993], [0.37095, -0.51550]];

#[derive(Clone, Copy, Debug)]
pub struct Cavity {
    /// RMS difference to Ghia's u table, as a fraction of the lid speed.
    pub rms_u: f64,
    /// Lowest u on the centreline / U, and Ghia's.
    pub u_min: f64,
    pub u_min_ref: f64,
    pub v_max: f64,
    pub v_min: f64,
    pub v_ref: [f64; 2],
    pub steps: usize,
    pub secs: f64,
    pub blown: bool,
}

/// Lid-driven cavity, `n` cells across, run until the field stops changing.
/// `re_index`: 0, 1, 2 for Reynolds 100, 400, 1000.
pub fn cavity<R: Real>(n: usize, re_index: usize, model: Model, u0: f64, par: &Par) -> Cavity {
    cavity_cs::<R>(n, re_index, model, u0, 0.0, par)
}

/// As `cavity`, with a Smagorinsky constant.
pub fn cavity_cs<R: Real>(n: usize, re_index: usize, model: Model, u0: f64, cs: f64, par: &Par) -> Cavity {
    let re = [100.0, 400.0, 1000.0, 3200.0, 10000.0, 100000.0][re_index];
    let mut b = Builder::new([n, n, 1], [false, false, true]);
    let lid = b.add_bc(Bc::Velocity([u0, 0.0, 0.0]));
    b.set_face(1, true, lid);
    let nu = u0 * n as f64 / re;
    let mut f = Flow::<R>::new(b.build(), model, 3.0 * nu + 0.5, cs);
    let t = Instant::now();
    let chunk = (2.0 * n as f64 / u0) as usize;
    let probe = |f: &Flow<R>| -> Vec<f64> { (0..n).map(|j| 0.5 * (f.lat.macro_at(f.lat.cell(n / 2 - 1, j, 0))[1] + f.lat.macro_at(f.lat.cell(n / 2, j, 0))[1])).collect() };
    let mut last = probe(&f);
    let mut steps = 0;
    let mut blown = false;
    for _ in 0..60 {
        f.run(chunk, par);
        steps += chunk;
        if f.lat.blown() {
            blown = true;
            break;
        }
        let now = probe(&f);
        let d = now.iter().zip(&last).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        last = now;
        if d < 2e-5 * u0 {
            break;
        }
    }
    // u(y) on the vertical centreline, with the wall and lid values.
    let at = |y: f64| -> f64 {
        let g = y * n as f64 - 0.5;
        if g <= 0.0 {
            return last[0] * (y * n as f64) / 0.5;
        }
        if g >= n as f64 - 1.0 {
            let w = (g - (n as f64 - 1.0)) / 0.5;
            return last[n - 1] * (1.0 - w) + u0 * w;
        }
        let j = g.floor() as usize;
        last[j] + (last[j + 1] - last[j]) * (g - j as f64)
    };
    let mut ss = 0.0;
    for (y, u) in GHIA_Y.iter().zip(&GHIA_U[re_index.min(2)]) {
        ss += (at(*y) / u0 - u).powi(2);
    }
    let v: Vec<f64> = (0..n).map(|i| 0.5 * (f.lat.macro_at(f.lat.cell(i, n / 2 - 1, 0))[2] + f.lat.macro_at(f.lat.cell(i, n / 2, 0))[2]) / u0).collect();
    Cavity {
        rms_u: (ss / GHIA_Y.len() as f64).sqrt(),
        u_min: last.iter().cloned().fold(f64::MAX, f64::min) / u0,
        u_min_ref: GHIA_U[re_index.min(2)].iter().cloned().fold(f64::MAX, f64::min),
        v_max: v.iter().cloned().fold(f64::MIN, f64::max),
        v_min: v.iter().cloned().fold(f64::MAX, f64::min),
        v_ref: GHIA_V[re_index.min(2)],
        steps,
        secs: t.elapsed().as_secs_f64(),
        blown,
    }
}

/// Laminar pipe, uniform inflow: where the centreline reaches 99 % of its
/// final speed. Returns (entrance length / D measured, Durst et al. 2005,
/// centreline speed / mean speed far downstream, mass flow out / in,
/// density at the inlet / outlet, steps, seconds).
pub fn pipe_entrance(d: usize, re: f64, len_d: usize, u0: f64, par: &Par) -> (f64, f64, f64, f64, f64, usize, f64) {
    let l = len_d * d;
    let m = d + 2;
    let mut b = Builder::new([l, m, m], [false; 3]);
    let inlet = b.add_bc(Bc::Velocity([u0, 0.0, 0.0]));
    let outlet = b.add_bc(Bc::Pressure(0.0));
    b.set_face(0, false, inlet);
    b.set_face(0, true, outlet);
    let mid = (m as f64 - 1.0) / 2.0;
    let r = 0.5 * d as f64;
    b.solid_fn(BODY, |p| r - ((p[1] - mid).powi(2) + (p[2] - mid).powi(2)).sqrt());
    let nu = u0 * d as f64 / re;
    let mut f = Flow::<f32>::new(b.build(), DEFAULT, 3.0 * nu + 0.5, 0.0);
    f.lat.init(|_| (0.0, [u0, 0.0, 0.0]));
    let steps = (3.0 * l as f64 / u0) as usize;
    let t = Instant::now();
    f.run(steps, par);
    let jm = m / 2;
    // Centre of the pipe lies between four cells when m is even.
    let cl = |i: usize| -> f64 {
        if m % 2 == 0 {
            let mut s = 0.0;
            for (a, bb) in [(jm - 1, jm - 1), (jm - 1, jm), (jm, jm - 1), (jm, jm)] {
                s += f.lat.macro_at(f.lat.cell(i, a, bb))[1];
            }
            s / 4.0
        } else {
            f.lat.macro_at(f.lat.cell(i, jm, jm))[1]
        }
    };
    let fin = cl(l * 8 / 10);
    let mut le = f64::NAN;
    for i in 1..l {
        if cl(i) >= 0.99 * fin {
            let (a, bq) = (cl(i - 1), cl(i));
            le = (i as f64 - 1.0 + (0.99 * fin - a) / (bq - a) + 0.5) / d as f64;
            break;
        }
    }
    let durst = (0.619f64.powf(1.6) + (0.0567 * re).powf(1.6)).powf(1.0 / 1.6);
    let area = std::f64::consts::PI * r * r;
    let q_in = plane_mass_flow(&f.lat, 1);
    let q_out = plane_mass_flow(&f.lat, l - 2);
    let dens = (1.0 + plane_drho(&f.lat, 1)) / (1.0 + plane_drho(&f.lat, l - 2));
    (le, durst, fin / (plane_flow(&f.lat, l * 8 / 10) / area), q_out / q_in, dens, steps, t.elapsed().as_secs_f64())
}

/// Backward-facing step, expansion ratio 2, parabolic inflow, 2-D.
/// `re` is built on the mean inlet speed and twice the inlet height.
/// Returns (reattachment length / step height, steps, seconds).
pub fn backward_step(h: usize, re: f64, len_h: usize, par: &Par) -> (f64, usize, f64) {
    let ls = 3 * h;
    let l = ls + len_h * h;
    let mut b = Builder::new([l, 2 * h, 1], [false, false, true]);
    let um = 0.04;
    for j in 0..h {
        // Parabola over the inlet height, mean um.
        let y = (j as f64 + 0.5) / h as f64;
        let id = b.add_bc(Bc::Velocity([6.0 * um * y * (1.0 - y), 0.0, 0.0]));
        let c = b.cell(-1, (h + j) as i64, 0);
        b.tag[c] = id;
    }
    let outlet = b.add_bc(Bc::Pressure(0.0));
    b.set_face(0, true, outlet);
    b.tag_where(|p| (p[0] < ls && p[1] < h).then_some(BODY));
    let nu = um * 2.0 * h as f64 / re;
    let mut f = Flow::<f32>::new(b.build(), DEFAULT, 3.0 * nu + 0.5, 0.0);
    f.lat.init(|p| (0.0, [if p[1] >= h { um } else { 0.5 * um }, 0.0, 0.0]));
    let t = Instant::now();
    let chunk = (0.5 * l as f64 / um) as usize;
    let find = |f: &Flow<f32>| -> f64 {
        let u = |i: usize| f.lat.macro_at(f.lat.cell(i, 0, 0))[1];
        for i in ls + 2..l - 1 {
            if u(i) < 0.0 && u(i + 1) >= 0.0 {
                return (i as f64 + u(i) / (u(i) - u(i + 1)) + 0.5 - ls as f64) / h as f64;
            }
        }
        f64::NAN
    };
    let mut last = f64::NAN;
    let mut steps = 0;
    for _ in 0..40 {
        f.run(chunk, par);
        steps += chunk;
        let x = find(&f);
        if (x - last).abs() < 2e-3 {
            last = x;
            break;
        }
        last = x;
    }
    (last, steps, t.elapsed().as_secs_f64())
}

/// Sudden expansion of a square duct from side `a` to `2a`, plug inflow.
/// Returns (pressure recovery coefficient measured, Borda-Carnot value,
/// mass balance out / in, steps, seconds, blown).
pub fn sudden_expansion(a: usize, re: f64, model: Model, cs: f64, par: &Par) -> (f64, f64, f64, usize, f64, bool) {
    let (l1, l2) = (a, 20 * a);
    let l = l1 + l2;
    let m = 2 * a;
    let mut b = Builder::new([l, m, m], [false; 3]);
    let u1 = 0.06;
    let inlet = b.add_bc(Bc::Velocity([u1, 0.0, 0.0]));
    let outlet = b.add_bc(Bc::Pressure(0.0));
    b.set_face(0, false, inlet);
    b.set_face(0, true, outlet);
    let (lo, hi) = (a / 2, a / 2 + a);
    b.tag_where(|p| (p[0] < l1 && (p[1] < lo || p[1] >= hi || p[2] < lo || p[2] >= hi)).then_some(BODY));
    // Halo cells behind the solid part of the inlet face stay wall.
    for k in -1..=m as i64 {
        for j in -1..=m as i64 {
            if j < lo as i64 || j >= hi as i64 || k < lo as i64 || k >= hi as i64 {
                let c = b.cell(-1, j, k);
                b.tag[c] = TAG_WALL;
            }
        }
    }
    let nu = u1 * a as f64 / re;
    let mut f = Flow::<f32>::new(b.build(), model, 3.0 * nu + 0.5, cs);
    f.lat.init(|p| (0.0, [if p[0] < l1 { u1 } else { 0.25 * u1 }, 0.0, 0.0]));
    let t = Instant::now();
    let settle = (2.5 * l as f64 / (0.25 * u1) * 0.5) as usize;
    f.run(settle, par);
    let mut blown = f.lat.blown();
    // Time means of the section pressures.
    let every = 20;
    let samples = (1.5 * l as f64 / (0.25 * u1) * 0.5) as usize / every;
    let mut p = vec![0.0f64; l];
    let (mut qi, mut qo) = (0.0, 0.0);
    for _ in 0..samples {
        if blown {
            break;
        }
        f.run(every, par);
        for (i, v) in p.iter_mut().enumerate() {
            *v += plane_drho(&f.lat, i) / 3.0;
        }
        qi += plane_flow(&f.lat, 2);
        qo += plane_flow(&f.lat, l - 3);
        blown = f.lat.blown();
    }
    let p1 = p[l1 - 2] / samples as f64;
    let p2 = p[l1 + 2 * m..l - m].iter().cloned().fold(f64::MIN, f64::max) / samples as f64;
    let steps = settle + samples * every;
    ((p2 - p1) / (0.5 * u1 * u1), 2.0 * 0.25 * (1.0 - 0.25), qo / qi, steps, t.elapsed().as_secs_f64(), blown)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Drag {
    pub cd: f64,
    /// Standard error of the mean drag coefficient.
    pub cd_sem: f64,
    /// Swing (standard deviation) of the lift coefficient.
    pub cl_swing: f64,
    pub strouhal: f64,
    pub steps: usize,
    pub secs: f64,
    pub cells: usize,
    pub blown: bool,
}

/// Strouhal number from the zero crossings of a lift history.
fn strouhal(lift: &[f64], dt_steps: f64, d: f64, u: f64) -> f64 {
    let mean = lift.iter().sum::<f64>() / lift.len().max(1) as f64;
    let mut cross = Vec::new();
    for i in 1..lift.len() {
        let (a, b) = (lift[i - 1] - mean, lift[i] - mean);
        if a < 0.0 && b >= 0.0 {
            cross.push(i as f64 - 1.0 + a / (a - b));
        }
    }
    if cross.len() < 3 {
        return 0.0;
    }
    let period = (cross[cross.len() - 1] - cross[0]) / (cross.len() - 1) as f64 * dt_steps;
    d / (period * u)
}

/// Cylinder across a uniform stream, 2-D. `d` cells across; the box is
/// `22 d` long and `width_d x d` wide; side faces move with the stream.
pub fn cylinder(d: usize, re: f64, width_d: usize, model: Model, bouzidi: bool, times: f64, par: &Par) -> Drag {
    let (l, w) = (22 * d, width_d * d);
    let mut b = Builder::new([l, w, 1], [false, false, true]);
    b.bouzidi = bouzidi;
    let u0 = 0.06;
    let far = b.add_bc(Bc::Velocity([u0, 0.0, 0.0]));
    let out = b.add_bc(Bc::Pressure(0.0));
    b.set_face(1, false, far);
    b.set_face(1, true, far);
    b.set_face(0, false, far);
    b.set_face(0, true, out);
    let (cx, cy, r) = (6.0 * d as f64, 0.5 * w as f64 - 0.5 + 0.31, 0.5 * d as f64);
    b.solid_fn(BODY, |p| ((p[0] - cx).powi(2) + (p[1] - cy).powi(2)).sqrt() - r);
    // Sponge over the last two diameters.
    let s = b.s;
    b.sponge = vec![0.0; s[0] * s[1] * s[2]];
    for c in 0..b.sponge.len() {
        let x = (c % s[0]) as f64 - 1.0;
        let t = (x - (l as f64 - 2.0 * d as f64)) / (2.0 * d as f64);
        if t > 0.0 {
            b.sponge[c] = (0.3 * t * t) as f32;
        }
    }
    let cells = b.air_cells();
    let nu = u0 * d as f64 / re;
    let mut f = Flow::<f32>::new(b.build(), model, 3.0 * nu + 0.5, 0.0);
    f.lat.init(|_| (0.0, [u0, 0.0, 0.0]));
    let unit = d as f64 / u0;
    let t = Instant::now();
    let warm = (0.6 * times * unit) as usize;
    f.run(warm, par);
    let every = 4;
    let n = ((0.4 * times * unit) as usize) / every;
    let (mut fx, mut fy) = (Vec::with_capacity(n), Vec::with_capacity(n));
    let norm = 0.5 * u0 * u0 * d as f64;
    for _ in 0..n {
        f.run(every, par);
        let fo = f.lat.body_force(BODY);
        fx.push(fo[0] / norm);
        fy.push(fo[1] / norm);
    }
    let sx = crate::monitor::block_stat(&fx);
    let sy = crate::monitor::block_stat(&fy);
    Drag { cd: sx.mean, cd_sem: sx.sem, cl_swing: sy.swing, strouhal: strouhal(&fy, every as f64, d as f64, u0), steps: warm + n * every, secs: t.elapsed().as_secs_f64(), cells, blown: f.lat.blown() }
}

/// A sphere (`cube` false) or a cube face-on in a uniform stream, 3-D.
/// `l` cells across; box `10 l x w l x w l`.
pub fn bluff3d(l: usize, cube: bool, re: f64, w: usize, model: Model, cs: f64, bouzidi: bool, times: f64, par: &Par) -> Drag {
    let (nx, ny) = (10 * l, w * l);
    let mut b = Builder::new([nx, ny, ny], [false; 3]);
    b.bouzidi = bouzidi;
    let u0 = 0.06;
    let far = b.add_bc(Bc::Velocity([u0, 0.0, 0.0]));
    let out = b.add_bc(Bc::Pressure(0.0));
    for axis in 1..3 {
        b.set_face(axis, false, far);
        b.set_face(axis, true, far);
    }
    b.set_face(0, false, far);
    b.set_face(0, true, out);
    let (cx, cy, r) = (3.0 * l as f64, 0.5 * ny as f64 - 0.5 + 0.23, 0.5 * l as f64);
    let cz = 0.5 * ny as f64 - 0.5 + 0.11;
    if cube {
        b.solid_fn(BODY, |p| (p[0] - cx).abs().max((p[1] - cy).abs()).max((p[2] - cz).abs()) - r);
    } else {
        b.solid_fn(BODY, |p| ((p[0] - cx).powi(2) + (p[1] - cy).powi(2) + (p[2] - cz).powi(2)).sqrt() - r);
    }
    let s = b.s;
    b.sponge = vec![0.0; s[0] * s[1] * s[2]];
    for c in 0..b.sponge.len() {
        let x = (c % s[0]) as f64 - 1.0;
        let t = (x - (nx as f64 - 1.5 * l as f64)) / (1.5 * l as f64);
        if t > 0.0 {
            b.sponge[c] = (0.3 * t * t) as f32;
        }
    }
    let cells = b.air_cells();
    let nu = u0 * l as f64 / re;
    let mut f = Flow::<f32>::new(b.build(), model, 3.0 * nu + 0.5, cs);
    f.lat.init(|_| (0.0, [u0, 0.0, 0.0]));
    let unit = l as f64 / u0;
    let t = Instant::now();
    let warm = (0.5 * times * unit) as usize;
    f.run(warm, par);
    let every = 5;
    let n = ((0.5 * times * unit) as usize) / every;
    let area = if cube { (l * l) as f64 } else { std::f64::consts::PI * r * r };
    let norm = 0.5 * u0 * u0 * area;
    let (mut fx, mut fy) = (Vec::new(), Vec::new());
    let mut blown = f.lat.blown();
    for _ in 0..n {
        if blown {
            break;
        }
        f.run(every, par);
        let fo = f.lat.body_force(BODY);
        fx.push(fo[0] / norm);
        fy.push(fo[1] / norm);
        blown = !fo[0].is_finite();
    }
    blown |= f.lat.blown();
    let sx = crate::monitor::block_stat(&fx);
    let sy = crate::monitor::block_stat(&fy);
    Drag { cd: sx.mean, cd_sem: sx.sem, cl_swing: sy.swing, strouhal: 0.0, steps: warm + n * every, secs: t.elapsed().as_secs_f64(), cells, blown }
}

/// Decaying Taylor-Green vortex in a periodic box of `n` cells: does the
/// model survive `turns` turnover times at this relaxation time?
/// Returns (stable, kinetic energy at the end / at the start).
pub fn taylor_green<R: Real>(n: usize, model: Model, tau: f64, cs: f64, u0: f64, turns: f64, par: &Par) -> (bool, f64) {
    let b = Builder::new([n, n, n], [true; 3]);
    let mut f = Flow::<R>::new(b.build(), model, tau, cs);
    let k = 2.0 * std::f64::consts::PI / n as f64;
    f.lat.init(|p| {
        let (x, y, z) = (k * (p[0] as f64 + 0.5), k * (p[1] as f64 + 0.5), k * (p[2] as f64 + 0.5));
        let dr = 3.0 * u0 * u0 / 16.0 * ((2.0 * x).cos() + (2.0 * y).cos()) * ((2.0 * z).cos() + 2.0);
        (dr, [u0 * x.sin() * y.cos() * z.cos(), -u0 * x.cos() * y.sin() * z.cos(), 0.0])
    });
    let energy = |f: &Flow<R>| -> f64 {
        let mut e = 0.0;
        for c in 0..f.lat.cells() {
            if f.lat.kind[c] == 0 {
                let m = f.lat.macro_at(c);
                e += m[1] * m[1] + m[2] * m[2] + m[3] * m[3];
            }
        }
        e
    };
    let e0 = energy(&f);
    let steps = (turns * n as f64 / (2.0 * std::f64::consts::PI) / u0) as usize;
    let mut done = 0;
    while done < steps {
        let c = 200.min(steps - done);
        f.run(c, par);
        done += c;
        if f.lat.blown() {
            return (false, f64::NAN);
        }
        let e = energy(&f);
        if !e.is_finite() || e > 1.5 * e0 {
            return (false, e / e0);
        }
    }
    (true, energy(&f) / e0)
}

/// Two chambers of a closed box separated by a plate `thick` cells thick,
/// turned `angle` degrees about z; the left one starts at higher pressure.
/// Returns (share of the pressure difference left after `steps`, thin links
/// reported, odd links reported).
pub fn leak(n: usize, thick: f64, angle: f64, steps: usize, par: &Par) -> (f64, usize, usize) {
    use crate::voxel::{voxelise, Grid};
    use reopenscad_geom::testkit;
    let grid = Grid { origin: [0.0; 3], dx: 1.0, n: [n, n, n] };
    let mut b = Builder::new(grid.n, [false; 3]);
    // The plate is longer than the box, so it seals against the walls.
    let big = 2.0 * n as f64;
    let plate = testkit::cuboid([-0.5 * thick, -big, -big], [0.5 * thick, big, big], 0);
    let rot = testkit::rotation([0.0, 0.0, 1.0], angle.to_radians());
    let mid = 0.5 * n as f64 + 0.137;
    let plate = testkit::transform(&plate, &rot, [mid, mid, mid]);
    let rep = voxelise(&mut b, &grid, &plate, BODY);
    let (sn, cs) = angle.to_radians().sin_cos();
    let left = move |p: [usize; 3]| (p[0] as f64 + 0.5 - mid) * cs + (p[1] as f64 + 0.5 - mid) * sn < 0.0;
    let mut f = Flow::<f32>::new(b.build(), DEFAULT, 0.52, 0.0);
    let dr = 0.01;
    f.lat.init(|p| (if left(p) { dr } else { 0.0 }, [0.0; 3]));
    let side = |f: &Flow<f32>| -> (f64, f64) {
        let (mut a, mut na, mut bb, mut nb) = (0.0, 0, 0.0, 0);
        for k in 0..n {
            for j in 0..n {
                for i in 0..n {
                    let c = f.lat.cell(i, j, k);
                    if f.lat.kind[c] < GHOST {
                        if left([i, j, k]) {
                            a += f.lat.drho_at(c);
                            na += 1;
                        } else {
                            bb += f.lat.drho_at(c);
                            nb += 1;
                        }
                    }
                }
            }
        }
        (a / na.max(1) as f64, bb / nb.max(1) as f64)
    };
    f.run(steps, par);
    let (a, bb) = side(&f);
    ((a - bb) / dr, rep.thin_links, rep.odd_links)
}

/// Cell updates per second (millions) of a duct-like box with walls.
pub fn speed<R: Real>(n: usize, model: Model, threads: usize, steps: usize) -> (f64, f64) {
    let par = Par::new(threads);
    let b = Builder::new([n, n, n], [true, false, false]);
    let mut f = Flow::<R>::new(b.build(), model, 0.5005, 0.16);
    f.lat.gforce = [1e-6, 0.0, 0.0];
    f.run(2, &par);
    let t = Instant::now();
    f.run(steps, &par);
    ((n * n * n * steps) as f64 / t.elapsed().as_secs_f64() / 1e6, f.lat.bytes_per_cell())
}

/// Same field bits for any thread count.
pub fn deterministic(model: Model) -> bool {
    let run = |threads: usize| -> u64 {
        let par = Par::new(threads);
        let mut b = Builder::new([24, 20, 16], [true, false, false]);
        b.solid_fn(BODY, |p| ((p[0] - 9.3).powi(2) + (p[1] - 8.1).powi(2) + (p[2] - 7.7).powi(2)).sqrt() - 4.2);
        let mut f = Flow::<f32>::new(b.build(), model, 0.505, 0.16);
        f.lat.gforce = [2e-5, 0.0, 0.0];
        f.run(300, &par);
        f.lat.hash()
    };
    let h = run(1);
    [2, 3, 8].iter().all(|t| run(*t) == h)
}

const _: (u16, u16) = (TAG_BC, TAG_FLUID);

// ---------------------------------------------------------------- heat, fan

use crate::fan::{FanCurve, FanDisc};
use crate::heat::{Thermal, T_AIR, T_NONE, T_OPEN};

/// Wall of two materials between two held temperatures: largest cell
/// temperature error against the exact profile, as a share of the
/// temperature difference, and the CG iterations used.
pub fn two_material_wall(n1: usize, n2: usize, k1: f64, k2: f64) -> (f64, usize) {
    let mut b = Builder::new([n1 + n2, 2, 2], [false; 3]);
    b.set_face(0, false, 3);
    b.set_face(0, true, 4);
    b.tag_where(|p| Some(if p[0] < n1 { 5 } else { 6 }));
    let mut th = Thermal::new(&b.tag, b.s, [false; 3], 0.0, 1e-3, 1.0, 0.025, 1200.0, 0.6);
    th.set_fixed(3, 100.0);
    th.set_fixed(4, 20.0);
    th.set_solid(5, k1);
    th.set_solid(6, k2);
    let info = th.solve_solids::<f32>(None, 1e-12, 10_000, 1.0);
    let (r1, r2) = (n1 as f64 / k1, n2 as f64 / k2);
    let flux = 80.0 / (r1 + r2);
    let mut err: f64 = 0.0;
    for i in 0..n1 + n2 {
        let x = i as f64 + 0.5;
        let exact = if i < n1 { 100.0 - flux * x / k1 } else { 100.0 - flux * (r1 + (x - n1 as f64) / k2) };
        err = err.max((th.t[b.cell(i as i64, 0, 0)] - exact).abs() / 80.0);
    }
    (err, info.iters)
}

/// Decay rate of ln(T_wall - T_bulk) along x, fitted over columns `i0..i1`.
fn bulk_decay<R: Real>(lat: &Lattice<R>, th: &Thermal, t_wall: f64, i0: usize, i1: usize) -> f64 {
    let (mut sx, mut sy, mut sxx, mut sxy, mut m) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for i in i0..i1 {
        let (mut ut, mut us) = (0.0, 0.0);
        for k in 0..lat.n[2] {
            for j in 0..lat.n[1] {
                let c = lat.cell(i, j, k);
                if th.kind[c] == T_AIR {
                    let u = lat.u[c][0] as f64;
                    ut += u * th.t[c];
                    us += u;
                }
            }
        }
        let y = (t_wall - ut / us).ln();
        let x = i as f64;
        sx += x;
        sy += y;
        sxx += x * x;
        sxy += x * y;
        m += 1.0;
    }
    (m * sxy - sx * sy) / (m * sxx - sx * sx)
}

fn open_x_ends(th: &mut Thermal, t_in: f64) {
    let s = th.s;
    for z in 1..s[2] - 1 {
        for y in 1..s[1] - 1 {
            for (x, inner) in [(0, 1), (s[0] - 1, s[0] - 2)] {
                let c = x + s[0] * (y + s[1] * z);
                let ci = inner + s[0] * (y + s[1] * z);
                if th.kind[ci] == T_AIR {
                    th.kind[c] = T_OPEN;
                    th.t[c] = t_in;
                }
            }
        }
    }
}

/// Developed laminar flow between plates (`pipe` false, 2-D) or in a round
/// pipe held at one temperature: the Nusselt number far from the inlet.
/// `size`: gap or diameter in cells; `pe`: Peclet number on it.
/// Exact: 7.541 (plates), 3.657 (pipe).
pub fn nusselt(size: usize, pipe: bool, pe: f64, par: &Par) -> Measured {
    let u0 = 0.05;
    let l = if pipe { 8 * size } else { 24 * size };
    let m = if pipe { size + 2 } else { size };
    let mut b = Builder::new([l, m, if pipe { m } else { 1 }], [true, false, !pipe]);
    let mid = (m as f64 - 1.0) / 2.0;
    let r = 0.5 * size as f64;
    if pipe {
        b.solid_fn(BODY, |p| r - ((p[1] - mid).powi(2) + (p[2] - mid).powi(2)).sqrt());
    }
    let cells = b.air_cells();
    let tags = b.tag.clone();
    let wall = if pipe { BODY } else { TAG_WALL };
    let (tau, nu) = (0.8, 0.1);
    let mut f = Flow::<f32>::new(b.build(), DEFAULT, tau, 0.0);
    f.lat.store_u();
    if pipe {
        f.lat.gforce = [8.0 * nu * u0 / (r * r), 0.0, 0.0];
        f.lat.init(|p| {
            let rr = ((p[1] as f64 - mid).powi(2) + (p[2] as f64 - mid).powi(2)) / (r * r);
            (0.0, [2.0 * u0 * (1.0 - rr).max(0.0), 0.0, 0.0])
        });
    } else {
        let h = size as f64;
        f.lat.gforce = [12.0 * nu * u0 / (h * h), 0.0, 0.0];
        f.lat.init(|p| {
            let y = (p[1] as f64 + 0.5) / h;
            (0.0, [6.0 * u0 * y * (1.0 - y), 0.0, 0.0])
        });
    }
    let t = Instant::now();
    f.run((0.3 * (size * size) as f64 / nu) as usize + 200, par);
    let alpha = u0 * size as f64 / pe;
    // dx = dt = 1, rho cp = 1: conductivity equals diffusivity.
    let mut th = Thermal::new(&tags, f.lat.s, [false, false, !pipe], 0.0, 1.0, 1.0, alpha, 1.0, tau);
    th.set_fixed(wall, 1.0);
    open_x_ends(&mut th, 0.0);
    let steps = (3.0 * l as f64 / u0) as usize;
    for _ in 0..steps {
        th.step_air(&f.lat, par);
    }
    let slope = bulk_decay(&f.lat, &th, 1.0, l * 5 / 8, l * 7 / 8);
    // Mean speed as resolved, so the result does not depend on the wall
    // position error of the flow.
    let area = if pipe { std::f64::consts::PI * r * r } else { size as f64 };
    let um = plane_flow(&f.lat, l / 2) / area;
    let value = if pipe { -um * (size * size) as f64 / (4.0 * alpha) * slope } else { -um * (size * size) as f64 / alpha * slope };
    Measured { value, exact: if pipe { 3.657 } else { 7.541 }, steps, secs: t.elapsed().as_secs_f64(), cells }
}

#[derive(Clone, Copy, Debug)]
pub struct NatConv {
    pub nu: f64,
    pub u_max: f64,
    pub v_max: f64,
    pub steps: usize,
    pub secs: f64,
    pub blown: bool,
}

/// de Vahl Davis (1983) benchmark values: (Nu mean, u max, v max) for
/// Ra = 1e4, 1e5, 1e6; speeds in units of diffusivity / height.
pub const DE_VAHL_DAVIS: [[f64; 3]; 3] = [[2.243, 16.178, 19.617], [4.519, 34.73, 68.59], [8.800, 64.63, 219.36]];

/// Square cavity, hot left wall, cold right wall, air (Pr 0.71), 2-D.
pub fn natural_cavity(n: usize, ra: f64, par: &Par) -> NatConv {
    let pr = 0.71;
    let uc = 0.12;
    let mut b = Builder::new([n, n, 1], [false, false, true]);
    b.set_face(0, false, 3);
    b.set_face(0, true, 4);
    let tags = b.tag.clone();
    let h = n as f64;
    let nu = uc * h * (pr / ra).sqrt();
    let alpha = nu / pr;
    let tau = 3.0 * nu + 0.5;
    let mut f = Flow::<f32>::new(b.build(), DEFAULT, tau, 0.0);
    f.lat.store_u();
    let mut th = Thermal::new(&tags, f.lat.s, [false, false, true], 0.0, 1.0, 1.0, alpha, 1.0, tau);
    th.set_fixed(3, 0.5);
    th.set_fixed(4, -0.5);
    // g beta dT H = uc^2, gravity along -y.
    let g = [0.0, -uc * uc / h, 0.0];
    let nus = |th: &Thermal, f: &Flow<f32>| -> f64 { (0..n).map(|j| 2.0 * (0.5 - th.t[f.lat.cell(0, j, 0)])).sum::<f64>() };
    let t = Instant::now();
    let chunk = (0.01 * h * h / alpha) as usize;
    let mut steps = 0;
    let mut last = 0.0;
    let mut blown = false;
    for round in 0..120 {
        for _ in 0..chunk {
            th.buoyancy(&mut f.lat, g, 1.0, 0.0, par);
            f.step(par);
            th.step_air(&f.lat, par);
        }
        steps += chunk;
        let now = nus(&th, &f);
        if !now.is_finite() || f.lat.blown() {
            blown = true;
            break;
        }
        if round > 10 && (now - last).abs() < 2e-5 * now.abs() {
            last = now;
            break;
        }
        last = now;
    }
    let mut u_max: f64 = 0.0;
    let mut v_max: f64 = 0.0;
    for j in 0..n {
        let u = 0.5 * (f.lat.u[f.lat.cell(n / 2 - 1, j, 0)][0] + f.lat.u[f.lat.cell(n / 2, j, 0)][0]) as f64;
        u_max = u_max.max(u.abs());
        let v = 0.5 * (f.lat.u[f.lat.cell(j, n / 2 - 1, 0)][1] + f.lat.u[f.lat.cell(j, n / 2, 0)][1]) as f64;
        v_max = v_max.max(v.abs());
    }
    NatConv { nu: last, u_max: u_max * h / alpha, v_max: v_max * h / alpha, steps, secs: t.elapsed().as_secs_f64(), blown }
}

/// Thin hot plate along a laminar stream, 2-D: mean Nusselt number over its
/// length `l` (cells) against 0.664 Re^0.5 Pr^(1/3).
pub fn hot_plate(l: usize, re: f64, par: &Par) -> Measured {
    let pr = 0.71;
    let u0 = 0.06;
    let (nx, ny) = (3 * l, 2 * l);
    let mut b = Builder::new([nx, ny, 1], [false, false, true]);
    let far = b.add_bc(Bc::Velocity([u0, 0.0, 0.0]));
    let out = b.add_bc(Bc::Pressure(0.0));
    b.set_face(1, false, far);
    b.set_face(1, true, far);
    b.set_face(0, false, far);
    b.set_face(0, true, out);
    let (x0, y0) = (l / 2, ny / 2 - 1);
    b.tag_where(|p| (p[0] >= x0 && p[0] < x0 + l && (p[1] == y0 || p[1] == y0 + 1)).then_some(BODY));
    // Sponge over the last third of a plate length, or the wake breaks the outlet.
    let s = b.s;
    b.sponge = vec![0.0; s[0] * s[1] * s[2]];
    for c in 0..b.sponge.len() {
        let t = ((c % s[0]) as f64 - 1.0 - (nx as f64 - l as f64 / 3.0)) / (l as f64 / 3.0);
        if t > 0.0 {
            b.sponge[c] = (0.3 * t * t) as f32;
        }
    }
    let cells = b.air_cells();
    let tags = b.tag.clone();
    let nu = u0 * l as f64 / re;
    let alpha = nu / pr;
    let tau = 3.0 * nu + 0.5;
    let mut f = Flow::<f32>::new(b.build(), DEFAULT, tau, 0.0);
    f.lat.store_u();
    f.lat.init(|_| (0.0, [u0, 0.0, 0.0]));
    let mut th = Thermal::new(&tags, f.lat.s, [false, false, true], 0.0, 1.0, 1.0, alpha, 1.0, tau);
    th.set_fixed(BODY, 1.0);
    let t = Instant::now();
    let steps = (6.0 * nx as f64 / u0) as usize;
    for _ in 0..steps {
        f.step(par);
        th.step_air(&f.lat, par);
    }
    // Mean over both long faces; the two end faces are left out.
    let mut q = 0.0;
    for i in x0..x0 + l {
        for (j, jw) in [(y0 - 1, y0), (y0 + 2, y0 + 1)] {
            q += alpha * (th.t[f.lat.cell(i, jw, 0)] - th.t[f.lat.cell(i, j, 0)]) / 0.5;
        }
    }
    let value = q / (2.0 * l as f64) * l as f64 / alpha;
    Measured { value, exact: 0.664 * re.sqrt() * pr.powf(1.0 / 3.0), steps, secs: t.elapsed().as_secs_f64(), cells }
}

/// A block that releases heat on the floor of a small duct with a fixed
/// inflow: heat carried out through the open faces / heat released, the
/// block's hottest temperature rise, and the heat crossing its surface /
/// heat released. The two ratios are means over the same steps (the last
/// quarter of the run) of the thermal solver's own budget terms.
pub fn heated_block(scale: usize, par: &Par) -> (f64, f64, f64, usize, f64) {
    let r = heated_block_run(scale, 0.2, 50, par);
    (r.carried, r.rise, r.surface, r.steps, r.seconds)
}

/// Result of `heated_block_run`; shares are of the heat released.
#[derive(Clone, Copy, Debug)]
pub struct BlockBudget {
    pub carried: f64,
    pub surface: f64,
    pub stored: f64,
    /// Hottest rise of the block, K.
    pub rise: f64,
    /// Largest |T - ambient| of any air cell at the end, K.
    pub air_max: f64,
    /// Worst relative residual of the solid solves.
    pub residual: f64,
    pub steps: usize,
    pub seconds: f64,
}

/// `heated_block` with the power and the steps between solid solves given.
/// With `watts` 0 the shares are absolute watts.
pub fn heated_block_run(scale: usize, watts: f64, solid_every: usize, par: &Par) -> BlockBudget {
    use crate::units::{Air, Limits, Units};
    let air = Air::at(20.0);
    let dx_mm = 2.0 / scale as f64;
    let un = Units::choose(dx_mm, 1.5, &air, &Limits::default());
    let (nx, ny) = (40 * scale, 10 * scale);
    let mut b = Builder::new([nx, ny, ny], [false; 3]);
    let u_in = 1.0 * un.dt / un.dx;
    let inlet = b.add_bc(Bc::Velocity([u_in, 0.0, 0.0]));
    let out = b.add_bc(Bc::Pressure(0.0));
    b.set_face(0, false, inlet);
    b.set_face(0, true, out);
    let (bx, bw) = (10 * scale, 4 * scale);
    b.tag_where(|p| (p[0] >= bx && p[0] < bx + bw && p[1] < 2 * scale && p[2] >= 3 * scale && p[2] < 7 * scale).then_some(BODY));
    let tags = b.tag.clone();
    let mut f = Flow::<f32>::new(b.build(), DEFAULT, un.tau, 0.16);
    f.lat.store_u();
    f.lat.store_tau();
    f.lat.init(|_| (0.0, [u_in, 0.0, 0.0]));
    let mut th = Thermal::new(&tags, f.lat.s, [false; 3], 20.0, un.dx, un.dt, air.k, air.rho * air.cp, un.tau);
    th.set_solid(BODY, 5.0);
    th.set_power(BODY, watts);
    let t = Instant::now();
    let steps = (8.0 * nx as f64 / u_in) as usize;
    let (mut carried, mut surface, mut stored, mut n) = (0.0, 0.0, 0.0, 0usize);
    let mut residual: f64 = 0.0;
    for s in 0..steps {
        f.step(par);
        th.step_air(&f.lat, par);
        if s % solid_every == solid_every - 1 {
            residual = residual.max(th.solve_solids(Some(&f.lat), 1e-8, 2000, 1.0).rel_res);
        }
        if s > steps * 3 / 4 {
            carried += th.open_heat;
            surface += th.wall_heat;
            stored += th.stored;
            n += 1;
        }
    }
    let w = if watts != 0.0 { watts } else { 1.0 } * n.max(1) as f64;
    let rise = th.max_of(BODY).map_or(f64::NAN, |m| m.0 - 20.0);
    let air_max = (0..th.kind.len()).filter(|c| th.kind[*c] == T_AIR).map(|c| (th.t[c] - 20.0).abs()).fold(0.0, f64::max);
    BlockBudget { carried: carried / w, surface: surface / w, stored: stored / w, rise, air_max, residual, steps, seconds: t.elapsed().as_secs_f64() }
}

/// Fan in a closed loop of square duct (periodic), laminar: the flow the
/// simulation settles at against the hand solution (fan curve = duct loss,
/// loss from the exact duct formula). Returns it and the pressure rise ratio.
pub fn fan_loop(a: usize, len: usize, curve_kind: usize, par: &Par) -> (Measured, f64) {
    let b = Builder::new([len, a, a], [true, false, false]);
    let cells = b.air_cells();
    let tau = 0.8;
    let mut f = Flow::<f32>::new(b.build(), DEFAULT, tau, 0.0);
    f.lat.store_u();
    f.lat.enable_force();
    let nu = f.nu();
    // Duct loss: dp = q nu len / (K a^4).
    let res = nu * len as f64 / (square_duct_k() * (a as f64).powi(4));
    let q_free = 0.06 * (a * a) as f64;
    let p0 = 0.6 * res * q_free;
    let curve = match curve_kind {
        0 => FanCurve::new(vec![[0.0, p0], [q_free, 0.0]]),
        _ => FanCurve::new(vec![[0.0, p0], [0.3 * q_free, 0.9 * p0], [0.7 * q_free, 0.35 * p0], [q_free, 0.0]]),
    };
    let exact = curve.meet(|q| res * q);
    let mut disc_cells = Vec::new();
    for i in 2..5 {
        for k in 0..a {
            for j in 0..a {
                disc_cells.push(f.lat.cell(i, j, k) as u32);
            }
        }
    }
    let mut fan = FanDisc::new(disc_cells, [1.0, 0.0, 0.0], (a * a) as f64, curve);
    let steps = (1.5 * (a * a) as f64 / nu) as usize;
    let t = Instant::now();
    for _ in 0..steps {
        fan.apply(&mut f.lat, false);
        f.step(par);
    }
    let q = plane_flow(&f.lat, len / 2);
    let dp_ratio = fan.dp / fan.curve.pressure(exact);
    (Measured { value: q, exact, steps, secs: t.elapsed().as_secs_f64(), cells }, dp_ratio)
}

const _: u8 = T_NONE;

// ------------------------------------------------- meshes for the API cases

use reopenscad_geom::Mesh;

/// A tube from rings of matching inner and outer outlines (counter-clockwise
/// seen from +z), closed by flat rims at both ends.
pub fn ring_tube(rings: &[(f64, Vec<[f64; 2]>, Vec<[f64; 2]>)]) -> Mesh {
    let m = rings[0].1.len();
    let mut mesh = Mesh::new();
    for (z, inner, outer) in rings {
        for p in inner.iter().chain(outer.iter()) {
            mesh.verts.push([p[0], p[1], *z]);
        }
    }
    let v = |ring: usize, outer: bool, i: usize| (ring * 2 * m + if outer { m } else { 0 } + i % m) as u32;
    for r in 0..rings.len() - 1 {
        for i in 0..m {
            // Outer skin faces outward, inner skin faces the axis.
            mesh.tris.push([v(r, true, i), v(r, true, i + 1), v(r + 1, true, i + 1)]);
            mesh.tris.push([v(r, true, i), v(r + 1, true, i + 1), v(r + 1, true, i)]);
            mesh.tris.push([v(r, false, i), v(r + 1, false, i + 1), v(r, false, i + 1)]);
            mesh.tris.push([v(r, false, i), v(r + 1, false, i), v(r + 1, false, i + 1)]);
        }
    }
    let last = rings.len() - 1;
    for i in 0..m {
        // Rims: bottom faces -z, top faces +z.
        mesh.tris.push([v(0, false, i), v(0, false, i + 1), v(0, true, i + 1)]);
        mesh.tris.push([v(0, false, i), v(0, true, i + 1), v(0, true, i)]);
        mesh.tris.push([v(last, false, i), v(last, true, i + 1), v(last, false, i + 1)]);
        mesh.tris.push([v(last, false, i), v(last, true, i), v(last, true, i + 1)]);
    }
    mesh.src = vec![0; mesh.tris.len()];
    mesh
}

fn outline(m: usize, f: impl Fn(f64) -> [f64; 2]) -> Vec<[f64; 2]> {
    (0..m).map(|i| f((i as f64 + 0.5) / m as f64 * std::f64::consts::TAU)).collect()
}

/// Point where the ray at angle `a` leaves a `w x h` rectangle.
fn rect_point(a: f64, w: f64, h: f64) -> [f64; 2] {
    let (s, c) = a.sin_cos();
    let t = (0.5 * w / c.abs().max(1e-12)).min(0.5 * h / s.abs().max(1e-12));
    [t * c, t * s]
}

/// Straight tube with a `w x h` rectangular bore along z, wall `wall` thick.
pub fn rect_tube(w: f64, h: f64, wall: f64, z0: f64, z1: f64) -> Mesh {
    let corner = |sx: f64, sy: f64, g: f64| [sx * (0.5 * w + g), sy * (0.5 * h + g)];
    let ring = |g: f64| vec![corner(1.0, 1.0, g), corner(-1.0, 1.0, g), corner(-1.0, -1.0, g), corner(1.0, -1.0, g)];
    ring_tube(&[(z0, ring(0.0), ring(wall)), (z1, ring(0.0), ring(wall))])
}

/// Round tube along z.
pub fn round_tube(d: f64, wall: f64, z0: f64, z1: f64, m: usize) -> Mesh {
    let ring = |r: f64| outline(m, |a| [r * a.cos(), r * a.sin()]);
    ring_tube(&[(z0, ring(0.5 * d), ring(0.5 * d + wall)), (z1, ring(0.5 * d), ring(0.5 * d + wall))])
}

/// A fan duct: a loft from a 38 mm round bore at z = 0 to a
/// 20 x 10 mm slot at z = 60, wall 1.2 mm.
pub fn duct44() -> Mesh {
    let (m, levels) = (64, 24);
    let mut rings = Vec::new();
    for k in 0..=levels {
        let t = k as f64 / levels as f64;
        let prof = |grow: f64| {
            outline(m, |a| {
                let c = [(19.0 + grow) * a.cos(), (19.0 + grow) * a.sin()];
                let r = rect_point(a, 20.0 + 2.0 * grow, 10.0 + 2.0 * grow);
                [(1.0 - t) * c[0] + t * r[0], (1.0 - t) * c[1] + t * r[1]]
            })
        };
        rings.push((60.0 * t, prof(0.0), prof(1.2)));
    }
    ring_tube(&rings)
}

/// That fan duct as an API setup at cell size `grid` mm.
pub fn duct44_setup(grid: f64) -> crate::api::Setup {
    use crate::api::*;
    let mut s = Setup::new([-22.0, -22.0, -12.0], [22.0, 22.0, 78.0], grid);
    s.parts.push(Part { name: "Duct".into(), mesh: duct44(), thermal: None, watts: 0.0 });
    s.parts.push(Part { name: "Fan".into(), mesh: round_tube(38.0, 1.0, -10.0, 0.0, 64), thermal: None, watts: 0.0 });
    let z = [0.0, 0.0, 1.0];
    s.openings.push(Opening {
        name: "fan".into(),
        region: Region::Disc { centre: [0.0, 0.0, -5.0], axis: z, d: 38.0, hub: 16.0, layers: 3.0 },
        axis: z,
        kind: OpeningKind::Fan(vec![[0.0, 32.0], [6.0, 24.0], [10.0, 12.0], [13.6, 0.0]]),
    });
    s.openings.push(Opening { name: "slot".into(), region: Region::Rect { centre: [0.0, 0.0, 59.0], axis: z, across: [1.0, 0.0, 0.0], size: [20.0, 10.0], layers: 1.0 }, axis: z, kind: OpeningKind::Gate });
    s.openings.push(Opening { name: "intake".into(), region: Region::Disc { centre: [0.0, 0.0, -9.0], axis: z, d: 38.0, hub: 0.0, layers: 1.0 }, axis: z, kind: OpeningKind::Gate });
    s.probes.push(Probe { name: "jet".into(), at: [0.0, 0.0, 70.0] });
    s
}

/// Round tube of bore `d0` that narrows to `d1` between `zc0` and `zc1`.
pub fn nozzle(d0: f64, d1: f64, wall: f64, z0: f64, zc0: f64, zc1: f64, z1: f64, m: usize) -> Mesh {
    let ring = |r: f64| outline(m, |a| [r * a.cos(), r * a.sin()]);
    let mut rings = vec![(z0, ring(0.5 * d0), ring(0.5 * d0 + wall))];
    for k in 0..=8 {
        let t = k as f64 / 8.0;
        let d = d0 + (d1 - d0) * t;
        rings.push((zc0 + (zc1 - zc0) * t, ring(0.5 * d), ring(0.5 * d + wall)));
    }
    rings.push((z1, ring(0.5 * d1), ring(0.5 * d1 + wall)));
    ring_tube(&rings)
}

/// A 60 mm fan blowing through a tube that narrows to 30 mm. The fan curve
/// is made up (a typical 60 x 25 mm axial fan), not a datasheet.
pub fn scene_fan_duct(grid: f64) -> crate::api::Setup {
    use crate::api::*;
    let mut s = Setup::new([-34.0, -34.0, -20.0], [34.0, 34.0, 160.0], grid);
    s.parts.push(Part { name: "Duct".into(), mesh: nozzle(58.0, 30.0, 1.6, 0.0, 50.0, 90.0, 110.0, 64), thermal: None, watts: 0.0 });
    let z = [0.0, 0.0, 1.0];
    s.openings.push(Opening {
        name: "fan".into(),
        region: Region::Disc { centre: [0.0, 0.0, 12.0], axis: z, d: 58.0, hub: 26.0, layers: 3.0 },
        axis: z,
        kind: OpeningKind::Fan(vec![[0.0, 60.0], [15.0, 45.0], [30.0, 24.0], [45.0, 0.0]]),
    });
    s.openings.push(Opening { name: "exit".into(), region: Region::Disc { centre: [0.0, 0.0, 108.0], axis: z, d: 30.0, hub: 0.0, layers: 1.0 }, axis: z, kind: OpeningKind::Gate });
    s.probes.push(Probe { name: "jet".into(), at: [0.0, 0.0, 130.0] });
    s
}

/// A closed 150 mm box: a 40 mm fan pulls air in through the floor, a 5 W
/// block sits in the middle, air leaves through a 60 x 20 mm slot in the lid.
pub fn scene_box(grid: f64) -> crate::api::Setup {
    use crate::api::*;
    let mut s = Setup::new([0.0, 0.0, 0.0], [150.0, 150.0, 150.0], grid);
    s.faces = Faces::Closed;
    s.ambient = 25.0;
    let z = [0.0, 0.0, 1.0];
    let mut tube = round_tube(40.0, 2.0, -2.0, 14.0, 48);
    for p in tube.verts.iter_mut() {
        p[0] += 75.0;
        p[1] += 75.0;
    }
    s.parts.push(Part { name: "Shroud".into(), mesh: tube, thermal: None, watts: 0.0 });
    s.parts.push(Part { name: "Source".into(), mesh: reopenscad_geom::testkit::cuboid([55.0, 55.0, 60.0], [95.0, 95.0, 72.0], 0), thermal: Some(Solid { k: 20.0, emissivity: 0.0 }), watts: 5.0 });
    s.openings.push(Opening { name: "intake".into(), region: Region::Disc { centre: [75.0, 75.0, 0.0], axis: z, d: 40.0, hub: 0.0, layers: 1.0 }, axis: z, kind: OpeningKind::Outlet });
    s.openings.push(Opening {
        name: "fan".into(),
        region: Region::Disc { centre: [75.0, 75.0, 7.0], axis: z, d: 40.0, hub: 16.0, layers: 2.0 },
        axis: z,
        kind: OpeningKind::Fan(vec![[0.0, 32.0], [6.0, 24.0], [10.0, 12.0], [13.6, 0.0]]),
    });
    s.openings.push(Opening { name: "vent".into(), region: Region::Rect { centre: [75.0, 75.0, 150.0], axis: z, across: [1.0, 0.0, 0.0], size: [60.0, 20.0], layers: 1.0 }, axis: z, kind: OpeningKind::Outlet });
    s.probes.push(Probe { name: "above".into(), at: [75.0, 75.0, 110.0] });
    s
}

/// A 100 mm cube in a 5 m/s wind along z.
/// The front end's straight duct: 30 x 30 mm, 2 mm walls, along z from
/// -90 to 120, a fixed-rate fan `rate` m3/h at z = -85 and gates at -60,
/// 0 and 110.
pub fn straight_duct(rate: f64, grid: f64) -> crate::api::Setup {
    use crate::api::*;
    let mut s = Setup::new([-22.0, -22.0, -95.0], [22.0, 22.0, 160.0], grid);
    s.parts.push(Part { name: "Duct".into(), mesh: rect_tube(30.0, 30.0, 2.0, -90.0, 120.0), thermal: None, watts: 0.0 });
    let z = [0.0, 0.0, 1.0];
    let rect = |zc: f64| Region::Rect { centre: [0.0, 0.0, zc], axis: z, across: [1.0, 0.0, 0.0], size: [30.0, 30.0], layers: 1.0 };
    s.openings.push(Opening { name: "mouth".into(), region: rect(-85.0), axis: z, kind: OpeningKind::InletRate(rate) });
    for (name, zc) in [("a", -60.0), ("b", 0.0), ("c", 110.0)] {
        s.openings.push(Opening { name: name.into(), region: rect(zc), axis: z, kind: OpeningKind::Gate });
    }
    s
}

pub fn scene_wind(grid: f64) -> crate::api::Setup {
    use crate::api::*;
    let mut s = Setup::new([-200.0, -200.0, -250.0], [200.0, 200.0, 450.0], grid);
    s.faces = Faces::Wind([0.0, 0.0, 5.0]);
    s.parts.push(Part { name: "Body".into(), mesh: reopenscad_geom::testkit::cuboid([-50.0, -50.0, -50.0], [50.0, 50.0, 50.0], 0), thermal: None, watts: 0.0 });
    s
}
