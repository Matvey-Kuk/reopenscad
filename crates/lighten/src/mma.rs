//! The method of moving asymptotes (Svanberg 1987) for a design step with
//! more than one requirement: least f0 with every g[i] <= 0, from the
//! slopes of all of them. Each function is replaced by a sum of terms
//! p / (U - x) + q / (x - L) per variable, which bends the right way
//! whatever the sign of the slope; the replaced problem is solved through
//! its multipliers, one per requirement.
//!
//! Serial and in double precision: the same input gives the same bits.

/// What the method remembers between steps.
#[derive(Clone, Default)]
pub struct Mma {
    low: Vec<f64>,
    upp: Vec<f64>,
    x1: Vec<f64>,
    x2: Vec<f64>,
    steps: usize,
}

/// The most a multiplier may reach: a requirement that cannot be met inside
/// the step's bounds is then given up for this step, not the step itself.
const MULTIPLIER_MAX: f64 = 1e4;

impl Mma {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget the asymptotes (after the problem itself changed, as when the threshold is sharpened).
    pub fn restart(&mut self) {
        self.steps = 0;
    }

    /// One step from `x`, each variable inside `lo..hi`. `df0`: slope of
    /// the objective; `g[i]`, `dg[i]`: value and slope of requirement i
    /// (met when <= 0). Slopes are scaled here; values of `g` should be of
    /// the order of one when badly broken. Returns the new x and the multipliers.
    pub fn step(&mut self, x: &[f64], lo: &[f64], hi: &[f64], df0: &[f64], g: &[f64], dg: &[Vec<f64>]) -> (Vec<f64>, Vec<f64>) {
        let n = x.len();
        let m = g.len();
        if self.steps < 2 || self.low.len() != n {
            self.low = x.iter().map(|v| v - 0.5).collect();
            self.upp = x.iter().map(|v| v + 0.5).collect();
        } else {
            for j in 0..n {
                let turn = (x[j] - self.x1[j]) * (self.x1[j] - self.x2[j]);
                let f = if turn < 0.0 { 0.7 } else if turn > 0.0 { 1.2 } else { 1.0 };
                let l = x[j] - f * (self.x1[j] - self.low[j]);
                let u = x[j] + f * (self.upp[j] - self.x1[j]);
                self.low[j] = l.clamp(x[j] - 10.0, x[j] - 0.01);
                self.upp[j] = u.clamp(x[j] + 0.01, x[j] + 10.0);
            }
        }
        self.x2 = std::mem::take(&mut self.x1);
        self.x1 = x.to_vec();
        self.steps += 1;
        let (low, upp) = (&self.low, &self.upp);
        let alpha: Vec<f64> = (0..n).map(|j| lo[j].max(low[j] + 0.1 * (x[j] - low[j]))).collect();
        let beta: Vec<f64> = (0..n).map(|j| hi[j].min(upp[j] - 0.1 * (upp[j] - x[j]))).collect();
        // Rows: 0 the objective, 1.. the requirements, each scaled.
        let rows: Vec<&[f64]> = std::iter::once(df0).chain(dg.iter().map(|d| d.as_slice())).collect();
        // Scaled to a mean slope of one: slopes of a design span many orders
        // of magnitude, and scaled to the largest the small term below would
        // drown all but a few cells.
        let scale: Vec<f64> = rows.iter().map(|d| 1.0 / (d.iter().map(|v| v.abs()).sum::<f64>() / n.max(1) as f64).max(1e-300)).collect();
        let mut p = vec![vec![0.0f64; n]; m + 1];
        let mut q = vec![vec![0.0f64; n]; m + 1];
        let mut b = vec![0.0f64; m + 1];
        for i in 0..=m {
            for j in 0..n {
                let d = rows[i][j] * scale[i];
                let (up, dn) = (d.max(0.0), (-d).max(0.0));
                let (ux, xl) = (upp[j] - x[j], x[j] - low[j]);
                p[i][j] = ux * ux * (1.001 * up + 0.001 * dn + 1e-5);
                q[i][j] = xl * xl * (0.001 * up + 1.001 * dn + 1e-5);
                b[i] += p[i][j] / ux + q[i][j] / xl;
            }
            if i > 0 {
                b[i] -= g[i - 1] * scale[i];
            }
        }
        // x for given multipliers, and the replaced requirements there.
        let at = |lam: &[f64], xs: &mut [f64], out: &mut [f64]| {
            out.iter_mut().for_each(|v| *v = 0.0);
            for j in 0..n {
                let (mut pj, mut qj) = (p[0][j], q[0][j]);
                for i in 0..m {
                    pj += lam[i] * p[i + 1][j];
                    qj += lam[i] * q[i + 1][j];
                }
                let (sp, sq) = (pj.sqrt(), qj.sqrt());
                let v = ((sp * low[j] + sq * upp[j]) / (sp + sq)).clamp(alpha[j], beta[j]);
                xs[j] = v;
                for i in 0..m {
                    out[i] += p[i + 1][j] / (upp[j] - v) + q[i + 1][j] / (v - low[j]);
                }
            }
            for i in 0..m {
                out[i] -= b[i + 1];
            }
        };
        let mut lam = vec![0.0f64; m];
        let mut xs = vec![0.0f64; n];
        let mut gs = vec![0.0f64; m];
        // One multiplier at a time: the replaced requirement falls as its own multiplier rises.
        for _ in 0..30 {
            let before = lam.clone();
            for i in 0..m {
                lam[i] = 0.0;
                at(&lam, &mut xs, &mut gs);
                if gs[i] <= 0.0 {
                    continue;
                }
                lam[i] = MULTIPLIER_MAX;
                at(&lam, &mut xs, &mut gs);
                if gs[i] > 0.0 {
                    continue;
                }
                // Bisection on a logarithmic scale between 1e-9 and the most.
                let (mut a, mut c) = ((1e-9f64).ln(), MULTIPLIER_MAX.ln());
                for _ in 0..48 {
                    let mid = 0.5 * (a + c);
                    lam[i] = mid.exp();
                    at(&lam, &mut xs, &mut gs);
                    if gs[i] > 0.0 {
                        a = mid;
                    } else {
                        c = mid;
                    }
                }
                lam[i] = c.exp();
            }
            let moved = (0..m).map(|i| (lam[i] - before[i]).abs() / (1e-9 + lam[i].abs().max(before[i].abs()))).fold(0.0f64, f64::max);
            if moved < 1e-4 {
                break;
            }
        }
        at(&lam, &mut xs, &mut gs);
        (xs, lam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Least x0^2 + x1^2 + x2^2 with x0 + x1 + x2 >= 1.5 and x0 >= 0.8: (0.8, 0.35, 0.35).
    #[test]
    fn two_requirements() {
        let mut m = Mma::new();
        let mut x = vec![0.5f64; 3];
        for _ in 0..60 {
            let df0: Vec<f64> = x.iter().map(|v| 2.0 * v).collect();
            let g = [1.5 - x.iter().sum::<f64>(), 0.8 - x[0]];
            let dg = vec![vec![-1.0; 3], vec![-1.0, 0.0, 0.0]];
            x = m.step(&x, &[0.0; 3], &[1.0; 3], &df0, &g, &dg).0;
        }
        for (got, want) in x.iter().zip([0.8, 0.35, 0.35]) {
            assert!((got - want).abs() < 2e-3, "{x:?}");
        }
    }
}
