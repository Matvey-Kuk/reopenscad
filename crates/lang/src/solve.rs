//! `solve` (linear equations and least squares) and `minimize` (everything else).

use crate::diag::Result;
use crate::eval::Interp;
use crate::funcs::{BFn, A};
use crate::value::*;

/// Least-squares solution of `a x = b` by Householder QR with column pivoting.
/// `a` is m x n row-major with m >= n; `b` is m x k. Returns n x k, or None if rank deficient.
pub fn least_squares(a: &[f64], m: usize, n: usize, b: &[f64], k: usize) -> Option<Vec<f64>> {
    let mut a = a.to_vec();
    let mut b = b.to_vec();
    let mut perm: Vec<usize> = (0..n).collect();
    let scale = a.iter().fold(0.0f64, |s, x| s.max(x.abs()));
    if scale == 0.0 {
        return None;
    }
    let tol = scale * 1e-12 * (m.max(n) as f64);
    for j in 0..n {
        // pivot: the remaining column with the largest norm
        let (mut best, mut best_n) = (j, -1.0);
        for c in j..n {
            let s: f64 = (j..m).map(|i| a[i * n + c] * a[i * n + c]).sum();
            if s > best_n {
                best = c;
                best_n = s;
            }
        }
        if best != j {
            for i in 0..m {
                a.swap(i * n + j, i * n + best);
            }
            perm.swap(j, best);
        }
        let norm = best_n.sqrt();
        if norm <= tol {
            return None;
        }
        let alpha = if a[j * n + j] > 0.0 { -norm } else { norm };
        let mut v: Vec<f64> = (j..m).map(|i| a[i * n + j]).collect();
        v[0] -= alpha;
        let vv: f64 = v.iter().map(|x| x * x).sum();
        if vv > 0.0 {
            for c in j..n {
                let d: f64 = (j..m).map(|i| v[i - j] * a[i * n + c]).sum::<f64>() * 2.0 / vv;
                for i in j..m {
                    a[i * n + c] -= d * v[i - j];
                }
            }
            for c in 0..k {
                let d: f64 = (j..m).map(|i| v[i - j] * b[i * k + c]).sum::<f64>() * 2.0 / vv;
                for i in j..m {
                    b[i * k + c] -= d * v[i - j];
                }
            }
        }
    }
    let mut x = vec![0.0; n * k];
    for c in 0..k {
        for j in (0..n).rev() {
            let mut s = b[j * k + c];
            for t in j + 1..n {
                s -= a[j * n + t] * x[perm[t] * k + c];
            }
            x[perm[j] * k + c] = s / a[j * n + j];
        }
    }
    Some(x)
}

/// `solve(a, b)`: x with `a * x = b`. With more equations than unknowns, the least-squares fit.
fn f_solve(_: &mut Interp, a: &mut A) -> Result<Value> {
    let m = match &a.v[0] {
        Value::Mat(m) => m.clone(),
        v => return Err(a.ty(format!("`a` must be a matrix: one row of coefficients per equation, got {}", v.describe()))),
    };
    let (rows, n) = (m.rows(), m.cols);
    if rows < n {
        return Err(a.ty(format!("{rows} equation{} cannot determine {n} unknowns", if rows == 1 { "" } else { "s" })));
    }
    let (b, k, vector): (Vec<f64>, usize, bool) = match &a.v[1] {
        Value::Nums(b) if b.len() == rows => (b.to_vec(), 1, true),
        Value::Mat(b) if b.rows() == rows => (b.data.clone(), b.cols, false),
        v => return Err(a.ty(format!("`b` must have one value per equation ({rows}), got {}", v.describe()))),
    };
    if m.data.iter().chain(&b).any(|x| !x.is_finite()) {
        return Err(a.ty("the equations contain a number that is not finite"));
    }
    match least_squares(&m.data, rows, n, &b, k) {
        Some(x) => Ok(if vector { Value::nums(x) } else { Value::mat(k, x) }),
        None => Err(a.ty("the equations do not determine one solution: some are repeats or combinations of others")),
    }
}

/// `minimize(f, start, step=, tol=1e-9, max_iter=)`: Nelder-Mead search for the `x` that makes
/// `f(x)` smallest. `start` is a number or a list. Returns `{x, value, iterations, converged}`.
fn f_minimize(it: &mut Interp, a: &mut A) -> Result<Value> {
    match minimize(it, a) {
        Err(d) if d.kind == crate::diag::ErrorKind::Unknown => Ok(Value::unknown(&d.message)),
        r => r,
    }
}

fn minimize(it: &mut Interp, a: &mut A) -> Result<Value> {
    let f = a.v[0].clone();
    if !matches!(f, Value::Func(_)) {
        return Err(a.ty(format!("`f` must be a function, as in `minimize(function(x) (x - 2)^2, 0)`, got {}", f.describe())));
    }
    let (x0, scalar): (Vec<f64>, bool) = match &a.v[1] {
        Value::Num(n) => (vec![*n], true),
        Value::Nums(v) if !v.is_empty() => (v.to_vec(), false),
        v => return Err(a.ty(format!("`start` must be a number or a list of numbers, got {}", v.describe()))),
    };
    let n = x0.len();
    let tol = a.num_or(3, 1e-9)?;
    let max_iter = a.num_or(4, 200.0 * n as f64 + 400.0)? as usize;
    let span = a.span;
    let name = a.name;
    let eval = |it: &mut Interp, x: &[f64]| -> Result<f64> {
        let arg = if scalar { Value::Num(x[0]) } else { Value::nums(x.to_vec()) };
        match it.call_value(&f, vec![arg], span)? {
            Value::Num(v) if !v.is_nan() => Ok(v),
            // a measurement that could not be made: the search has nothing to go on
            Value::Unknown(r) => Err(crate::diag::Diagnostic::new(crate::diag::ErrorKind::Unknown, span, format!("{name}: the function is unknown at x = {} ({r})", if scalar { crate::value::fmt_num(x[0]) } else { Value::nums(x.to_vec()).repr() }))),
            v => Err(crate::diag::Diagnostic::new(crate::diag::ErrorKind::Type, span, format!("{name}: the function must return a number, got {}", v.describe()))),
        }
    };
    let mut simplex: Vec<(Vec<f64>, f64)> = Vec::with_capacity(n + 1);
    let f0 = eval(it, &x0)?;
    simplex.push((x0.clone(), f0));
    for i in 0..n {
        let mut x = x0.clone();
        let step = if a.has(2) {
            a.num(2)?
        } else if x[i] != 0.0 {
            0.05 * x[i].abs()
        } else {
            0.1
        };
        x[i] += step;
        let fx = eval(it, &x)?;
        simplex.push((x, fx));
    }
    let mut iterations = 0;
    let mut converged = false;
    while iterations < max_iter {
        simplex.sort_by(|p, q| p.1.partial_cmp(&q.1).unwrap_or(std::cmp::Ordering::Equal));
        let (best, worst) = (simplex[0].1, simplex[n].1);
        let size = simplex[1..].iter().map(|s| s.0.iter().zip(&simplex[0].0).map(|(p, q)| (p - q).abs()).fold(0.0, f64::max)).fold(0.0, f64::max);
        let xscale = simplex[0].0.iter().fold(1.0f64, |m, x| m.max(x.abs()));
        if (worst - best).abs() <= tol * (best.abs() + tol) && size <= tol.sqrt() * xscale || size <= 1e-14 * xscale {
            converged = true;
            break;
        }
        iterations += 1;
        let centroid: Vec<f64> = (0..n).map(|j| simplex[..n].iter().map(|s| s.0[j]).sum::<f64>() / n as f64).collect();
        let at = |t: f64| -> Vec<f64> { (0..n).map(|j| centroid[j] + t * (simplex[n].0[j] - centroid[j])).collect() };
        let xr = at(-1.0);
        let fr = eval(it, &xr)?;
        if fr < simplex[0].1 {
            let xe = at(-2.0);
            let fe = eval(it, &xe)?;
            simplex[n] = if fe < fr { (xe, fe) } else { (xr, fr) };
        } else if fr < simplex[n - 1].1 {
            simplex[n] = (xr, fr);
        } else {
            let xc = if fr < simplex[n].1 { at(-0.5) } else { at(0.5) };
            let fc = eval(it, &xc)?;
            if fc < simplex[n].1.min(fr) {
                simplex[n] = (xc, fc);
            } else {
                let b0 = simplex[0].0.clone();
                for s in simplex.iter_mut().skip(1) {
                    for j in 0..n {
                        s.0[j] = b0[j] + 0.5 * (s.0[j] - b0[j]);
                    }
                    s.1 = eval(it, &s.0)?;
                }
            }
        }
    }
    simplex.sort_by(|p, q| p.1.partial_cmp(&q.1).unwrap_or(std::cmp::Ordering::Equal));
    let (x, v) = simplex.swap_remove(0);
    Ok(Record::from_pairs(&[
        ("x", if scalar { Value::Num(x[0]) } else { Value::nums(x) }),
        ("value", Value::Num(v)),
        ("iterations", Value::Num(iterations as f64)),
        ("converged", Value::Bool(converged)),
    ]))
}

const fn b(name: &'static str, params: &'static [&'static str], f: crate::funcs::F) -> BFn {
    BFn { name, params, f, sees_unknown: false, fast: None }
}

pub static FUNCS: &[BFn] = &[b("solve", &["a", "b"], f_solve), b("minimize", &["f", "start", "step?", "tol?", "max_iter?"], f_minimize)];
