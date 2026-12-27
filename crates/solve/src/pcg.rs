//! Preconditioned conjugate gradients on one level.
use crate::operator::Level;
use crate::par::{axpy, dot, xpby, Par, CHUNK};

pub trait Preconditioner {
    /// z = M^-1 r, symmetric positive.
    fn precondition(&mut self, r: &[f64], z: &mut [f64], par: &Par);
    /// True when M^-1 changes from call to call (then CG runs in its
    /// flexible form, one more dot product per step).
    fn varies(&self) -> bool {
        false
    }
}

/// Diagonal scaling: the baseline.
pub struct Jacobi<'a>(pub &'a Level);

impl Preconditioner for Jacobi<'_> {
    fn precondition(&mut self, r: &[f64], z: &mut [f64], par: &Par) {
        let d = &self.0.dinv;
        par.chunks(z, 3 * CHUNK, |k, c| {
            let o = k * 3 * CHUNK;
            for (q, zq) in c.iter_mut().enumerate() {
                *zq = d[o + q] * r[o + q];
            }
        });
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Stats {
    pub iters: usize,
    /// |b - K x| / |b| by the recurrence.
    pub rel_res: f64,
    pub converged: bool,
    /// p.Kp or r.z was not positive: the preconditioner or matrix is broken.
    pub breakdown: bool,
    /// Stopped by the caller's flag.
    pub cancelled: bool,
}

/// Solves K x = b from x = 0, to `tol` on the relative residual.
pub fn pcg(a: &Level, b: &[f64], x: &mut [f64], pc: &mut dyn Preconditioner, tol: f64, max_iter: usize, par: &Par) -> Stats {
    x.fill(0.0);
    pcg_from(a, b, x, pc, tol, max_iter, par, &mut |_, _| true)
}

/// As `pcg`, starting from the given `x` (zero at held dofs). `step(iteration,
/// residual)` is called after every iteration; returning false stops the solve.
#[allow(clippy::too_many_arguments)]
pub fn pcg_from(
    a: &Level,
    b: &[f64],
    x: &mut [f64],
    pc: &mut dyn Preconditioner,
    tol: f64,
    max_iter: usize,
    par: &Par,
    step: &mut dyn FnMut(usize, f64) -> bool,
) -> Stats {
    let n = b.len();
    let bnorm = dot(b, b, par).sqrt();
    let mut st = Stats { iters: 0, rel_res: 0.0, converged: true, breakdown: false, cancelled: false };
    if bnorm == 0.0 {
        x.fill(0.0);
        return st;
    }
    let mut r = vec![0.0; n];
    let mut z = vec![0.0; n];
    let mut q = vec![0.0; n];
    a.apply(x, &mut r, par);
    crate::par::sub_from(b, &mut r, par);
    st.rel_res = dot(&r, &r, par).sqrt() / bnorm;
    if st.rel_res <= tol {
        return st;
    }
    // A start value from another matrix (the last design step's answer) is
    // first scaled to the size that fits this one best: x times
    // (b.x) / (x.Kx), which never makes it worse. One that is still worse
    // than none is dropped.
    {
        let bx = dot(b, x, par);
        // K x = b - r.
        let xkx = bx - dot(&r, x, par);
        if bx > 0.0 && xkx > 0.0 {
            let s = bx / xkx;
            if (s - 1.0).abs() > 1e-3 {
                for i in 0..n {
                    r[i] = b[i] - s * (b[i] - r[i]);
                    x[i] *= s;
                }
                st.rel_res = dot(&r, &r, par).sqrt() / bnorm;
            }
        }
        if st.rel_res > 1.0 {
            x.fill(0.0);
            r.copy_from_slice(b);
            st.rel_res = 1.0;
        }
        if st.rel_res <= tol {
            return st;
        }
    }
    pc.precondition(&r, &mut z, par);
    let mut p = z.clone();
    let mut rz = dot(&r, &z, par);
    st.converged = false;
    for it in 1..=max_iter {
        a.apply(&p, &mut q, par);
        let pq = dot(&p, &q, par);
        if !(pq > 0.0) || !(rz > 0.0) {
            st.breakdown = true;
            break;
        }
        let alpha = rz / pq;
        axpy(alpha, &p, x, par);
        axpy(-alpha, &q, &mut r, par);
        st.iters = it;
        st.rel_res = dot(&r, &r, par).sqrt() / bnorm;
        if st.rel_res <= tol {
            st.converged = true;
            break;
        }
        if !step(it, st.rel_res) {
            st.cancelled = true;
            break;
        }
        pc.precondition(&r, &mut z, par);
        let rz_new = dot(&r, &z, par);
        // Flexible form: z.(r_new - r_old) = -alpha z.q.
        let beta = if pc.varies() { -alpha * dot(&z, &q, par) / rz } else { rz_new / rz };
        xpby(&z, beta, &mut p, par);
        rz = rz_new;
    }
    st
}
