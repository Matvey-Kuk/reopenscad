//! Robust fits of lines, planes, circles, cylinders and cones, rounded rectangles, polynomials
//! and smooth patches.
//!
//! Every fit works the same way:
//! 1. at most `max_points` points are used, taken at an even stride (stated in the result);
//! 2. a starting shape comes from least median of squares: many candidate shapes through
//!    minimal random samples (fixed seed), keeping the one whose median residual is smallest,
//!    which tolerates up to half the points being outliers;
//! 3. it is refined by iteratively reweighted least squares with Tukey's biweight, the noise
//!    scale re-estimated each round from the median absolute residual;
//! 4. inliers are the points the last round still gave weight to (within 4.685 noise scales);
//!    `rms` is over inliers, `coverage` is the fraction of the shape that has inliers next to it.
//!
//! A fit that cannot be trusted returns a [`FitError`] instead of numbers.

use crate::linalg::*;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitOptions {
    /// Most points used by one fit.
    pub max_points: usize,
    /// A fit with a smaller share of inliers fails.
    pub min_inlier_fraction: f64,
    /// A fit with less coverage fails. `None` uses each fit's own default.
    pub min_coverage: Option<f64>,
    /// Rounded rectangle: each straight side needs inliers along this share of its length.
    pub min_side_coverage: f64,
    /// Rounded rectangle: largest rms accepted. `None`: the larger of four times the scan's own
    /// noise along the outline, 0.2% of the shorter side, and 0.05 mm.
    pub max_rms: Option<f64>,
    /// The scatter of the points is never taken to be smaller than this, in mm. For a mesh
    /// built with a known curve error (a part's `$fe`): its flat faces are exact and its
    /// round ones are off by up to that much, which must not make the round ones outliers.
    pub sigma_floor: f64,
    /// Rounded rectangle: the sides that must be measured, as `[+x, +y, -x, -y]` of the
    /// rectangle turned the least from the axes. `None`: all four. With a choice, only those
    /// sides are held to `min_side_coverage`, and the outline as a whole need not be covered.
    pub sides: Option<[bool; 4]>,
    /// Rounded rectangle: the corners that must be measured, as `[+x+y, -x+y, -x-y, +x-y]`.
    /// `None`: any two of the four. With a choice: all of those (none: the radius is not
    /// checked, and should not be used).
    pub corners: Option<[bool; 4]>,
    pub seed: u64,
}

impl Default for FitOptions {
    fn default() -> Self {
        FitOptions { max_points: 200_000, min_inlier_fraction: 0.5, min_coverage: None, min_side_coverage: 0.5, max_rms: None, sigma_floor: 0.0, sides: None, corners: None, seed: 1 }
    }
}

/// Why a fit is not trustworthy.
#[derive(Clone, Debug, PartialEq)]
pub enum FitError {
    TooFewPoints { have: usize, need: usize },
    /// The points do not determine the shape (all on one line, one spot, ...).
    Degenerate(String),
    /// Too few points agree with the best shape found.
    LowInliers { fraction: f64, need: f64 },
    /// Too little of the shape has data.
    LowCoverage { coverage: f64, need: f64, what: &'static str },
    NotConverged(String),
    /// The points scatter around the best shape by too much for its size: they are not that
    /// shape.
    Scattered { sigma: f64, size: f64 },
    /// A shape was found but failed an acceptance gate. `candidate` gives its numbers so the
    /// reader can judge; they are not a measurement.
    Rejected { reason: String, candidate: String },
}

impl fmt::Display for FitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FitError::TooFewPoints { have, need } => write!(f, "only {have} points, at least {need} are needed"),
            FitError::Degenerate(s) | FitError::NotConverged(s) => f.write_str(s),
            FitError::Scattered { sigma, size } => write!(f, "the points scatter by {sigma:.3} mm around the best fit, too much for a shape {size:.3} mm across"),
            FitError::Rejected { reason, candidate } => write!(f, "no trustworthy fit: {reason}. Best candidate, not a measurement: {candidate}"),
            FitError::LowInliers { fraction, need } => {
                write!(f, "only {:.0}% of the points agree with the best fit (at least {:.0}% needed)", fraction * 100.0, need * 100.0)
            }
            FitError::LowCoverage { coverage, need, what } => {
                write!(f, "the points cover only {:.0}% of {what} (at least {:.0}% needed)", coverage * 100.0, need * 100.0)
            }
        }
    }
}

impl std::error::Error for FitError {}

/// How well a fit agrees with its points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quality {
    /// Root mean square distance of the inliers from the shape, mm.
    pub rms: f64,
    /// Fraction (0 to 1) of the shape that has inliers: of the circle's 360 degrees, the
    /// rectangle's outline, the plane's bounding rectangle, the line's or curve's length.
    pub coverage: f64,
    pub inliers: usize,
    /// Points the fit used, and how many were offered.
    pub used: usize,
    pub offered: usize,
    /// Robust noise scale of the residuals, mm.
    pub sigma: f64,
    /// Largest inlier distance, mm.
    pub max_deviation: f64,
}

const TUKEY: f64 = 4.685;

fn stride<T: Copy>(pts: &[T], max: usize) -> Vec<T> {
    if pts.len() <= max.max(1) {
        return pts.to_vec();
    }
    let n = max.max(1);
    (0..n).map(|i| pts[(i as u128 * pts.len() as u128 / n as u128) as usize]).collect()
}

fn floor_of(extent: f64) -> f64 {
    1e-9 * extent + 1e-12
}

/// Residual statistics for a finished fit.
fn quality(res: &[f64], offered: usize, coverage: f64, floor: f64) -> (Quality, Vec<bool>) {
    let sigma = robust_sigma(res).max(floor);
    let lim = TUKEY * sigma;
    let mut inl = vec![false; res.len()];
    let (mut n, mut ss, mut mx) = (0usize, 0.0, 0.0f64);
    for (i, r) in res.iter().enumerate() {
        if r.abs() <= lim {
            inl[i] = true;
            n += 1;
            ss += r * r;
            mx = mx.max(r.abs());
        }
    }
    let rms = if n > 0 { (ss / n as f64).sqrt() } else { 0.0 };
    (Quality { rms, coverage, inliers: n, used: res.len(), offered, sigma, max_deviation: mx }, inl)
}

fn check(q: &Quality, o: &FitOptions, default_cov: f64, what: &'static str) -> Result<(), FitError> {
    let frac = q.inliers as f64 / q.used.max(1) as f64;
    if frac < o.min_inlier_fraction {
        return Err(FitError::LowInliers { fraction: frac, need: o.min_inlier_fraction });
    }
    let need = o.min_coverage.unwrap_or(default_cov);
    if q.coverage < need {
        return Err(FitError::LowCoverage { coverage: q.coverage, need, what });
    }
    Ok(())
}

fn tukey_weights(res: &[f64], sigma: f64) -> Vec<f64> {
    let c = TUKEY * sigma;
    res.iter()
        .map(|r| {
            let u = r / c;
            if u.abs() < 1.0 {
                let k = 1.0 - u * u;
                k * k
            } else {
                0.0
            }
        })
        .collect()
}

/// Reweighted Levenberg-Marquardt on a residual function, numeric Jacobian.
/// Returns false when no step could be solved at all.
fn refine(p: &mut [f64], n: usize, res: &(dyn Fn(&[f64], usize) -> f64 + Sync), h: &[f64], floor: f64, rounds: usize) -> bool {
    let k = p.len();
    let eval = |p: &[f64]| -> Vec<f64> { (0..n).map(|i| res(p, i)).collect() };
    let mut r = eval(p);
    let mut lambda = 1e-3;
    let mut ok = true;
    for _ in 0..rounds {
        let sigma = robust_sigma(&r).max(floor);
        let w = tukey_weights(&r, sigma);
        let cost: f64 = r.iter().zip(&w).map(|(r, w)| w * r * r).sum();
        let mut jac = vec![0.0; n * k];
        let mut q = p.to_vec();
        for c in 0..k {
            q[c] = p[c] + h[c];
            let rc = eval(&q);
            q[c] = p[c];
            for i in 0..n {
                jac[i * k + c] = (rc[i] - r[i]) / h[c];
            }
        }
        let mut a = vec![0.0; k * k];
        let mut g = vec![0.0; k];
        for i in 0..n {
            if w[i] == 0.0 {
                continue;
            }
            let row = &jac[i * k..(i + 1) * k];
            for x in 0..k {
                g[x] += w[i] * row[x] * r[i];
                for y in x..k {
                    a[x * k + y] += w[i] * row[x] * row[y];
                }
            }
        }
        for x in 0..k {
            for y in 0..x {
                a[x * k + y] = a[y * k + x];
            }
        }
        let mut moved = false;
        let mut small = false;
        for _ in 0..10 {
            let mut m = a.clone();
            let mut d: Vec<f64> = g.iter().map(|x| -x).collect();
            for x in 0..k {
                m[x * k + x] = m[x * k + x] * (1.0 + lambda) + 1e-300;
            }
            if !solve(&mut m, &mut d, k) {
                lambda *= 10.0;
                ok = false;
                continue;
            }
            ok = true;
            let q: Vec<f64> = p.iter().zip(&d).map(|(p, d)| p + d).collect();
            let rq = eval(&q);
            let cq: f64 = rq.iter().zip(&w).map(|(r, w)| w * r * r).sum();
            if cq <= cost {
                small = d.iter().zip(h).all(|(d, h)| d.abs() <= 1e-4 * h);
                p.copy_from_slice(&q);
                r = rq;
                lambda = (lambda / 3.0).max(1e-12);
                moved = true;
                break;
            }
            lambda *= 4.0;
        }
        if !moved || small {
            break;
        }
    }
    ok
}

/// Fraction of `bins` that hold at least one value; values are in [0, 1).
fn occupied(vals: impl Iterator<Item = f64>, bins: usize) -> f64 {
    let mut seen = vec![false; bins];
    for v in vals {
        let b = ((v * bins as f64) as isize).clamp(0, bins as isize - 1) as usize;
        seen[b] = true;
    }
    seen.iter().filter(|&&s| s).count() as f64 / bins as f64
}

fn extent3(p: &[V3]) -> f64 {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for q in p {
        for k in 0..3 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    norm(sub(hi, lo))
}

fn finite3(p: &[V3]) -> Vec<V3> {
    p.iter().copied().filter(|q| q.iter().all(|x| x.is_finite())).collect()
}

fn weighted_pca(p: &[V3], w: &[f64]) -> Option<(V3, [f64; 3], [V3; 3])> {
    let sw: f64 = w.iter().sum();
    if !(sw > 0.0) {
        return None;
    }
    let mut c = [0.0; 3];
    for (q, w) in p.iter().zip(w) {
        c = add(c, scale(*q, *w));
    }
    c = scale(c, 1.0 / sw);
    let mut m = [[0.0; 3]; 3];
    for (q, w) in p.iter().zip(w) {
        let d = sub(*q, c);
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += w * d[i] * d[j];
            }
        }
    }
    let (vals, vecs) = eig3(m);
    Some((c, [vals[0] / sw, vals[1] / sw, vals[2] / sw], vecs))
}

// ---------------------------------------------------------------- plane

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaneFit {
    /// Unit normal and offset: the plane is `normal . x = offset`.
    pub normal: V3,
    pub offset: f64,
    /// Centre of the inliers, on the plane.
    pub centre: V3,
    /// In-plane directions of the inliers' longest and shortest spread, and the size of their
    /// bounding rectangle along them.
    pub u: V3,
    pub v: V3,
    pub size: [f64; 2],
    pub q: Quality,
}

/// Plane through 3D points. `towards` orients the normal (it will point to that side); without
/// it the normal's largest component is positive. Coverage is the share of the inliers'
/// bounding rectangle (16 x 16 cells) that holds inliers.
pub fn fit_plane(points: &[V3], towards: Option<V3>, o: &FitOptions) -> Result<PlaneFit, FitError> {
    let all = finite3(points);
    let p = stride(&all, o.max_points);
    if p.len() < 3 {
        return Err(FitError::TooFewPoints { have: p.len(), need: 3 });
    }
    let ext = extent3(&p);
    let floor = floor_of(ext).max(o.sigma_floor);
    // Least median of squares over planes through three points.
    let sub_ = stride(&p, 1000);
    let mut rng = Rng(o.seed);
    let mut best: Option<(f64, V3, f64)> = None;
    let mut res = vec![0.0; sub_.len()];
    for _ in 0..200 {
        let (a, b, c) = (sub_[rng.below(sub_.len())], sub_[rng.below(sub_.len())], sub_[rng.below(sub_.len())]);
        let n = unit(cross(sub(b, a), sub(c, a)));
        if n == [0.0; 3] {
            continue;
        }
        let d = dot(n, a);
        for (r, q) in res.iter_mut().zip(&sub_) {
            *r = (dot(n, *q) - d).abs();
        }
        let m = median(&mut res);
        if best.map_or(true, |b| m < b.0) {
            best = Some((m, n, d));
        }
    }
    let Some((_, mut n, mut d)) = best else { return Err(FitError::Degenerate("the points lie on one line".into())) };
    for _ in 0..20 {
        let r: Vec<f64> = p.iter().map(|q| dot(n, *q) - d).collect();
        let w = tukey_weights(&r, robust_sigma(&r).max(floor));
        let Some((c, _, vecs)) = weighted_pca(&p, &w) else { break };
        let n2 = if dot(vecs[0], n) < 0.0 { scale(vecs[0], -1.0) } else { vecs[0] };
        let moved = norm(sub(n2, n)) + (dot(n2, c) - d).abs() / ext.max(1e-300);
        n = n2;
        d = dot(n, c);
        if moved < 1e-13 {
            break;
        }
    }
    let flip = match towards {
        Some(t) => dot(n, t) < d,
        None => {
            let k = (0..3).max_by(|&i, &j| n[i].abs().total_cmp(&n[j].abs())).unwrap();
            n[k] < 0.0
        }
    };
    if flip {
        n = scale(n, -1.0);
        d = -d;
    }
    let r: Vec<f64> = p.iter().map(|q| dot(n, *q) - d).collect();
    let (mut q, inl) = quality(&r, points.len(), 0.0, floor);
    let ip: Vec<V3> = p.iter().zip(&inl).filter(|x| *x.1).map(|x| *x.0).collect();
    let Some((c, vals, vecs)) = weighted_pca(&ip, &vec![1.0; ip.len()]) else { return Err(FitError::Degenerate("no inliers".into())) };
    if !(vals[1] > 1e-18 * ext * ext) {
        return Err(FitError::Degenerate("the points lie on one line".into()));
    }
    // In-plane axes: longest spread first, made orthogonal to the fitted normal.
    let u = unit(sub(vecs[2], scale(n, dot(vecs[2], n))));
    let v = cross(n, u);
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for x in &ip {
        let e = sub(*x, c);
        let s = [dot(e, u), dot(e, v)];
        for k in 0..2 {
            lo[k] = lo[k].min(s[k]);
            hi[k] = hi[k].max(s[k]);
        }
    }
    let size = [hi[0] - lo[0], hi[1] - lo[1]];
    let mut seen = [false; 256];
    for x in &ip {
        let e = sub(*x, c);
        let s = [dot(e, u), dot(e, v)];
        let cell = |k: usize| if size[k] > 0.0 { (((s[k] - lo[k]) / size[k] * 16.0) as usize).min(15) } else { 0 };
        seen[cell(0) * 16 + cell(1)] = true;
    }
    q.coverage = seen.iter().filter(|&&s| s).count() as f64 / 256.0;
    check(&q, o, 0.0, "the plane's bounding rectangle")?;
    let centre = sub(c, scale(n, dot(n, c) - d));
    Ok(PlaneFit { normal: n, offset: d, centre, u, v, size, q })
}

/// The plane through picked points (three or more), by plain least squares: every point counts.
pub fn plane_through(points: &[V3]) -> Result<(V3, f64), FitError> {
    if points.len() < 3 {
        return Err(FitError::TooFewPoints { have: points.len(), need: 3 });
    }
    let (c, vals, vecs) = weighted_pca(points, &vec![1.0; points.len()]).ok_or_else(|| FitError::Degenerate("no points".into()))?;
    if !(vals[1] > 1e-12 * vals[2].max(1e-300)) {
        return Err(FitError::Degenerate("the points lie on one line".into()));
    }
    Ok((vecs[0], dot(vecs[0], c)))
}

// ---------------------------------------------------------------- line

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineFit {
    /// Middle of the inliers' span, and unit direction (largest component positive).
    pub point: V3,
    pub dir: V3,
    /// Ends of the inliers' span, and its length.
    pub ends: [V3; 2],
    pub length: f64,
    pub q: Quality,
}

/// Line through 3D points (use z = 0 for points of a section). Coverage is the share of the
/// span between the outermost inliers (50 bins) that holds inliers.
pub fn fit_line(points: &[V3], o: &FitOptions) -> Result<LineFit, FitError> {
    let all = finite3(points);
    let p = stride(&all, o.max_points);
    if p.len() < 2 {
        return Err(FitError::TooFewPoints { have: p.len(), need: 2 });
    }
    let ext = extent3(&p);
    let floor = floor_of(ext).max(o.sigma_floor);
    let dist = |c: V3, d: V3, q: V3| {
        let e = sub(q, c);
        norm(sub(e, scale(d, dot(e, d))))
    };
    let sub_ = stride(&p, 1000);
    let mut rng = Rng(o.seed);
    let mut best: Option<(f64, V3, V3)> = None;
    let mut res = vec![0.0; sub_.len()];
    for _ in 0..200 {
        let (a, b) = (sub_[rng.below(sub_.len())], sub_[rng.below(sub_.len())]);
        let d = unit(sub(b, a));
        if d == [0.0; 3] {
            continue;
        }
        for (r, q) in res.iter_mut().zip(&sub_) {
            *r = dist(a, d, *q);
        }
        let m = median(&mut res);
        if best.map_or(true, |b| m < b.0) {
            best = Some((m, a, d));
        }
    }
    let Some((_, mut c, mut d)) = best else { return Err(FitError::Degenerate("all points coincide".into())) };
    for _ in 0..20 {
        let r: Vec<f64> = p.iter().map(|q| dist(c, d, *q)).collect();
        let w = tukey_weights(&r, robust_sigma(&r).max(floor));
        let Some((c2, _, vecs)) = weighted_pca(&p, &w) else { break };
        let d2 = if dot(vecs[2], d) < 0.0 { scale(vecs[2], -1.0) } else { vecs[2] };
        let moved = norm(sub(d2, d));
        c = c2;
        d = d2;
        if moved < 1e-13 {
            break;
        }
    }
    let k = (0..3).max_by(|&i, &j| d[i].abs().total_cmp(&d[j].abs())).unwrap();
    if d[k] < 0.0 {
        d = scale(d, -1.0);
    }
    let r: Vec<f64> = p.iter().map(|q| dist(c, d, *q)).collect();
    let (mut q, inl) = quality(&r, points.len(), 0.0, floor);
    let ts: Vec<f64> = p.iter().zip(&inl).filter(|x| *x.1).map(|x| dot(sub(*x.0, c), d)).collect();
    let (lo, hi) = ts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, &t| (m.0.min(t), m.1.max(t)));
    if !(hi > lo) {
        return Err(FitError::Degenerate("all points coincide".into()));
    }
    q.coverage = occupied(ts.iter().map(|t| (t - lo) / (hi - lo)), 50);
    check(&q, o, 0.0, "the line's length")?;
    let ends = [add(c, scale(d, lo)), add(c, scale(d, hi))];
    Ok(LineFit { point: add(c, scale(d, 0.5 * (lo + hi))), dir: d, ends, length: hi - lo, q })
}

// ---------------------------------------------------------------- circle

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CircleFit {
    pub centre: V2,
    pub r: f64,
    pub d: f64,
    /// The arc that has data: start angle and sweep in degrees (360 for a full circle).
    pub arc_start_deg: f64,
    pub arc_sweep_deg: f64,
    pub q: Quality,
}

fn circle3(a: V2, b: V2, c: V2) -> Option<(V2, f64)> {
    let (bx, by, cx, cy) = (b[0] - a[0], b[1] - a[1], c[0] - a[0], c[1] - a[1]);
    let det = 2.0 * (bx * cy - by * cx);
    if det.abs() < 1e-12 * (bx * bx + by * by + cx * cx + cy * cy) || det == 0.0 {
        return None;
    }
    let (b2, c2) = (bx * bx + by * by, cx * cx + cy * cy);
    let (ux, uy) = ((cy * b2 - by * c2) / det, (bx * c2 - cx * b2) / det);
    Some(([a[0] + ux, a[1] + uy], (ux * ux + uy * uy).sqrt()))
}

fn extent2(p: &[V2]) -> f64 {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for q in p {
        for k in 0..2 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2)).sqrt()
}

fn lmeds_circle(p: &[V2], seed: u64) -> Option<(V2, f64)> {
    let s = stride(p, 1000);
    let mut rng = Rng(seed);
    let mut best: Option<(f64, V2, f64)> = None;
    let mut res = vec![0.0; s.len()];
    for _ in 0..300 {
        let Some((c, r)) = circle3(s[rng.below(s.len())], s[rng.below(s.len())], s[rng.below(s.len())]) else { continue };
        for (e, q) in res.iter_mut().zip(&s) {
            *e = (((q[0] - c[0]).powi(2) + (q[1] - c[1]).powi(2)).sqrt() - r).abs();
        }
        let m = median(&mut res);
        if best.map_or(true, |b| m < b.0) {
            best = Some((m, c, r));
        }
    }
    best.map(|b| (b.1, b.2))
}

/// Circle through 2D points. Coverage is the share of the circle's 360 degrees (72 bins) that
/// has inliers; below 10% (an arc under 36 degrees) the fit fails, because centre and radius
/// are then barely determined.
pub fn fit_circle(points: &[V2], o: &FitOptions) -> Result<CircleFit, FitError> {
    let all: Vec<V2> = points.iter().copied().filter(|q| q[0].is_finite() && q[1].is_finite()).collect();
    let p = stride(&all, o.max_points);
    if p.len() < 3 {
        return Err(FitError::TooFewPoints { have: p.len(), need: 3 });
    }
    let ext = extent2(&p);
    let floor = floor_of(ext).max(o.sigma_floor);
    let (c, r) = lmeds_circle(&p, o.seed).ok_or_else(|| FitError::Degenerate("the points lie on one line".into()))?;
    let mut par = [c[0], c[1], r];
    let res = |par: &[f64], i: usize| ((p[i][0] - par[0]).powi(2) + (p[i][1] - par[1]).powi(2)).sqrt() - par[2];
    let h = [1e-6 * ext.max(1e-9); 3];
    if !refine(&mut par, p.len(), &res, &h, floor, 40) {
        return Err(FitError::NotConverged("the circle fit could not be solved".into()));
    }
    if !(par[2] > 0.0) || !par.iter().all(|x| x.is_finite()) || par[2] > 1e6 * ext {
        return Err(FitError::Degenerate("the points do not bend enough to give a circle".into()));
    }
    let r: Vec<f64> = (0..p.len()).map(|i| res(&par, i)).collect();
    let (mut q, inl) = quality(&r, points.len(), 0.0, floor);
    let mut seen = [false; 72];
    for (x, _) in p.iter().zip(&inl).filter(|x| *x.1) {
        let a = (x[1] - par[1]).atan2(x[0] - par[0]).to_degrees().rem_euclid(360.0);
        seen[((a / 5.0) as usize).min(71)] = true;
    }
    q.coverage = seen.iter().filter(|&&s| s).count() as f64 / 72.0;
    // The covered arc: everything but the longest empty run.
    let (mut gap_at, mut gap_len) = (0usize, 0usize);
    for s in 0..72 {
        let mut l = 0;
        while l < 72 && !seen[(s + l) % 72] {
            l += 1;
        }
        if l > gap_len {
            gap_len = l;
            gap_at = s;
        }
    }
    let (mut arc_start_deg, mut arc_sweep_deg) = if gap_len == 0 { (0.0, 360.0) } else { ((((gap_at + gap_len) % 72) * 5) as f64, ((72 - gap_len) * 5) as f64) };
    // A handful of points (picked by hand, say) cannot fill 5-degree bins: there the covered
    // arc is everything but the widest gap between neighbouring points.
    if q.inliers < 144 {
        let mut ang: Vec<f64> = p.iter().zip(&inl).filter(|x| *x.1).map(|(x, _)| (x[1] - par[1]).atan2(x[0] - par[0]).to_degrees().rem_euclid(360.0)).collect();
        ang.sort_by(|a, b| a.total_cmp(b));
        if ang.len() >= 3 {
            let (mut gap, mut after) = (ang[0] + 360.0 - ang[ang.len() - 1], ang[0]);
            for w in ang.windows(2) {
                if w[1] - w[0] > gap {
                    gap = w[1] - w[0];
                    after = w[1];
                }
            }
            arc_start_deg = after;
            arc_sweep_deg = 360.0 - gap;
            q.coverage = q.coverage.max(arc_sweep_deg / 360.0);
        }
    }
    if q.sigma > 0.05 * par[2] {
        return Err(FitError::Scattered { sigma: q.sigma, size: 2.0 * par[2] });
    }
    check(&q, o, 0.1, "the circle")?;
    Ok(CircleFit { centre: [par[0], par[1]], r: par[2], d: 2.0 * par[2], arc_start_deg, arc_sweep_deg, q })
}

// ---------------------------------------------------------------- cylinder and cone

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CylinderFit {
    /// A point on the axis (at the middle of the data) and the unit axis direction (largest
    /// component positive).
    pub point: V3,
    pub axis: V3,
    /// Diameter at `point`. For a cone, also at the two ends of the data.
    pub d: f64,
    pub d_ends: [f64; 2],
    /// Ends of the data along the axis, and the length between them.
    pub ends: [V3; 2],
    pub length: f64,
    /// Half-angle of the cone in degrees: how much the wall leans from the axis. Positive when
    /// the diameter grows along `axis`. 0 when a straight cylinder was asked for.
    pub draft_deg: f64,
    pub q: Quality,
}

/// Cylinder, or cone when `cone` is true, through 3D points.
///
/// The axis direction needs a starting guess: `normals` (surface normals at the points, e.g.
/// from [`crate::query::points`]) give it directly as the direction no normal leans along;
/// without them the three principal directions of the points are each tried, and `axis_hint`
/// adds a fourth. Coverage is the share of the 360 degrees around the axis (72 bins) with
/// inliers; below 10% the fit fails.
pub fn fit_cylinder(points: &[V3], normals: Option<&[V3]>, axis_hint: Option<V3>, cone: bool, o: &FitOptions) -> Result<CylinderFit, FitError> {
    let all = finite3(points);
    let p = stride(&all, o.max_points.min(50_000));
    if p.len() < 6 {
        return Err(FitError::TooFewPoints { have: p.len(), need: 6 });
    }
    let ext = extent3(&p);
    let floor = floor_of(ext).max(o.sigma_floor);
    let ones = vec![1.0; p.len()];
    let (centroid, _, pc) = weighted_pca(&p, &ones).ok_or_else(|| FitError::Degenerate("no points".into()))?;
    let mut starts: Vec<V3> = Vec::new();
    if let Some(n) = normals {
        if n.len() == points.len() && !n.is_empty() {
            let mut m = [[0.0; 3]; 3];
            for v in stride(n, 20_000) {
                for i in 0..3 {
                    for j in 0..3 {
                        m[i][j] += v[i] * v[j];
                    }
                }
            }
            starts.push(eig3(m).1[0]);
        }
    }
    if let Some(a) = axis_hint {
        if unit(a) != [0.0; 3] {
            starts.push(unit(a));
        }
    }
    starts.extend_from_slice(&[pc[2], pc[1], pc[0]]);
    let small = stride(&p, 3000);
    let mut best: Option<(f64, Vec<f64>, V3, V3, V3, V3)> = None;
    for a0 in starts {
        let (e1, e2) = basis(a0);
        // Circle of the points seen along the axis.
        let flat: Vec<V2> = small.iter().map(|q| [dot(sub(*q, centroid), e1), dot(sub(*q, centroid), e2)]).collect();
        let Some((c2, r0)) = lmeds_circle(&flat, o.seed) else { continue };
        if !(r0 < 1e4 * ext) {
            continue;
        }
        let c0 = add(centroid, add(scale(e1, c2[0]), scale(e2, c2[1])));
        // Parameters: axis tilt (2), axis shift (2), radius, and slope for a cone.
        let model = |par: &[f64], q: V3| -> f64 {
            let a = unit(add(a0, add(scale(e1, par[0]), scale(e2, par[1]))));
            let c = add(c0, add(scale(e1, par[2]), scale(e2, par[3])));
            let e = sub(q, c);
            let t = dot(e, a);
            let rho = norm(sub(e, scale(a, t)));
            if cone {
                (rho - (par[4] + par[5] * (t - dot(sub(centroid, c), a)))) / (1.0 + par[5] * par[5]).sqrt()
            } else {
                rho - par[4]
            }
        };
        let mut par = vec![0.0, 0.0, 0.0, 0.0, r0];
        let mut h = vec![1e-7, 1e-7, 1e-7 * ext, 1e-7 * ext, 1e-7 * ext];
        if cone {
            par.push(0.0);
            h.push(1e-7);
        }
        let res_small = |par: &[f64], i: usize| model(par, small[i]);
        refine(&mut par, small.len(), &res_small, &h, floor, 30);
        let res = |par: &[f64], i: usize| model(par, p[i]);
        refine(&mut par, p.len(), &res, &h, floor, 30);
        if !par.iter().all(|x| x.is_finite()) || !(par[4] > 0.0) {
            continue;
        }
        let r: Vec<f64> = (0..p.len()).map(|i| res(&par, i)).collect();
        let score = robust_sigma(&r);
        if best.as_ref().map_or(true, |b| score < b.0) {
            best = Some((score, par, a0, e1, e2, c0));
        }
    }
    let Some((_, par, a0, e1, e2, c0)) = best else { return Err(FitError::Degenerate("no direction gives a round cross-section".into())) };
    let mut a = unit(add(a0, add(scale(e1, par[0]), scale(e2, par[1]))));
    let c = add(c0, add(scale(e1, par[2]), scale(e2, par[3])));
    let mut slope = if cone { par[5] } else { 0.0 };
    let tc = dot(sub(centroid, c), a);
    let kmax = (0..3).max_by(|&i, &j| a[i].abs().total_cmp(&a[j].abs())).unwrap();
    let sign = if a[kmax] < 0.0 { -1.0 } else { 1.0 };
    let radius_at = |t: f64| par[4] + slope * (t - tc);
    let r: Vec<f64> = p
        .iter()
        .map(|q| {
            let e = sub(*q, c);
            let t = dot(e, a);
            (norm(sub(e, scale(a, t))) - radius_at(t)) / (1.0 + slope * slope).sqrt()
        })
        .collect();
    let (mut q, inl) = quality(&r, points.len(), 0.0, floor);
    let mut seen = [false; 72];
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for (x, _) in p.iter().zip(&inl).filter(|x| *x.1) {
        let e = sub(*x, c);
        let t = dot(e, a);
        lo = lo.min(t);
        hi = hi.max(t);
        let ang = dot(e, e2).atan2(dot(e, e1)).to_degrees().rem_euclid(360.0);
        seen[((ang / 5.0) as usize).min(71)] = true;
    }
    q.coverage = seen.iter().filter(|&&s| s).count() as f64 / 72.0;
    if q.sigma > 0.05 * radius_at(tc) {
        return Err(FitError::Scattered { sigma: q.sigma, size: 2.0 * radius_at(tc) });
    }
    check(&q, o, 0.1, "the way round the axis")?;
    if !(hi > lo) {
        return Err(FitError::Degenerate("the points have no length along the axis".into()));
    }
    let mid = 0.5 * (lo + hi);
    let (mut ends, mut d_ends) = ([add(c, scale(a, lo)), add(c, scale(a, hi))], [2.0 * radius_at(lo), 2.0 * radius_at(hi)]);
    let point = add(c, scale(a, mid));
    let d = 2.0 * radius_at(mid);
    if sign < 0.0 {
        a = scale(a, -1.0);
        slope = -slope;
        ends.swap(0, 1);
        d_ends.swap(0, 1);
    }
    if !(d > 0.0) {
        return Err(FitError::Degenerate("the fitted diameter is not positive".into()));
    }
    Ok(CylinderFit { point, axis: a, d, d_ends, ends, length: hi - lo, draft_deg: slope.atan().to_degrees(), q })
}

// ---------------------------------------------------------------- rounded rectangle

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RRectFit {
    pub centre: V2,
    /// Full size along the rectangle's own x and y; `size[0] >= size[1]`.
    pub size: V2,
    /// Corner radius.
    pub r: f64,
    /// Angle of the rectangle's x axis in degrees, in (-90, 90].
    pub rotation_deg: f64,
    /// How many of the four corner arcs have inliers along at least half their length. With
    /// fewer than two the radius is not measured and the fit fails.
    pub corners_seen: usize,
    /// Share of each straight side (+x, +y, -x, -y in the rectangle's own frame) and of each
    /// corner arc (starting at +x +y, counter-clockwise) that has inliers.
    pub side_coverage: [f64; 4],
    pub corner_coverage: [f64; 4],
    /// The scan's own noise along the outline, mm, from neighbouring residuals.
    pub noise: f64,
    /// Sign changes of the residual along the outline, plus one. Few runs for many points means
    /// the outline wanders around the shape instead of scattering about it.
    pub sign_runs: usize,
    /// The rms the fit had to stay under.
    pub max_rms: f64,
    pub q: Quality,
}

/// Signed distance from `p` (in the rectangle's own frame) to a rounded rectangle.
fn rrect_sdf(p: V2, hw: f64, hh: f64, r: f64) -> f64 {
    let r = r.clamp(0.0, hw.min(hh));
    let (qx, qy) = (p[0].abs() - (hw - r), p[1].abs() - (hh - r));
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

/// Rounded rectangle through 2D points (an outline of a section).
///
/// Starts come from the rotation at which the points pile up most sharply on two pairs of
/// parallel lines (the straight sides) and from the narrowest bounding rectangle of the 2nd to
/// 98th percentile, each tried with several corner radii; the best after refinement wins. Coverage is the share of the outline (72 equal lengths) that has inliers; below
/// 25% the fit fails, and so does a fit with no data on any corner arc, since then nothing
/// measures the radius.
///
/// Acceptance gates, all stated in the result: enough inliers, 25% of the outline covered, every
/// straight side covered along half its length, two corner arcs covered along half theirs, and
/// rms under `max_rms`. A candidate that fails one comes back as `FitError::Rejected` with the
/// reason and its numbers.
pub fn fit_rrect(points: &[V2], o: &FitOptions) -> Result<RRectFit, FitError> {
    let all: Vec<V2> = points.iter().copied().filter(|q| q[0].is_finite() && q[1].is_finite()).collect();
    let p = stride(&all, o.max_points.min(50_000));
    if p.len() < 8 {
        return Err(FitError::TooFewPoints { have: p.len(), need: 8 });
    }
    let ext = extent2(&p);
    if !(ext > 0.0) {
        return Err(FitError::Degenerate("all points coincide".into()));
    }
    let floor = floor_of(ext).max(o.sigma_floor);
    let small = stride(&p, 2000);
    // Starts. (a) The rotation at which the points pile up most sharply on two pairs of
    // parallel lines, which is where the straight sides are, however many stray points there
    // are. (b) The narrowest bounding rectangle of the 2nd to 98th percentile, for shapes
    // with little straight side.
    let mut starts: Vec<(V2, f64, f64, f64)> = Vec::new();
    let mut best_box: Option<(f64, f64, [f64; 4])> = None;
    let mut best_peaks: Option<(usize, f64, [Option<(f64, f64)>; 2])> = None;
    let mut xs = vec![0.0; small.len()];
    let mut ys = vec![0.0; small.len()];
    let bin = ext / 256.0;
    let peaks = |v: &[f64]| -> (usize, Option<(f64, f64)>) {
        let lo = v.iter().fold(f64::INFINITY, |m, x| m.min(*x));
        let mut h = vec![0usize; 260];
        for x in v {
            h[(((x - lo) / bin) as usize).min(259)] += 1;
        }
        let win = |i: usize| h[i.saturating_sub(1)..(i + 2).min(260)].iter().sum::<usize>();
        let i1 = (0..260).max_by_key(|&i| win(i)).unwrap();
        let i2 = (0..260).filter(|&i| i + 4 <= i1 || i >= i1 + 4).max_by_key(|&i| win(i)).unwrap();
        let (c1, c2) = (win(i1), win(i2));
        let centre = |i: usize| {
            let (mut s, mut n) = (0.0, 0.0);
            for x in v {
                let b = (((x - lo) / bin) as usize).min(259);
                if b + 1 >= i && b <= i + 1 {
                    s += x;
                    n += 1.0;
                }
            }
            s / n
        };
        let strong = c2 * 20 >= v.len();
        (c1 + c2, strong.then(|| (centre(i1).min(centre(i2)), centre(i1).max(centre(i2)))))
    };
    for step in 0..180 {
        let th = (step as f64 * 0.5).to_radians();
        let (s, c) = th.sin_cos();
        for (i, q) in small.iter().enumerate() {
            xs[i] = q[0] * c + q[1] * s;
            ys[i] = -q[0] * s + q[1] * c;
        }
        let (sx, px) = peaks(&xs);
        let (sy, py) = peaks(&ys);
        if best_peaks.as_ref().map_or(true, |b| sx + sy > b.0) {
            best_peaks = Some((sx + sy, th, [px, py]));
        }
        let pct = |v: &mut Vec<f64>, f: f64| -> f64 {
            let k = ((v.len() - 1) as f64 * f).round() as usize;
            *v.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1
        };
        let b = [pct(&mut xs, 0.02), pct(&mut xs, 0.98), pct(&mut ys, 0.02), pct(&mut ys, 0.98)];
        let area = (b[1] - b[0]) * (b[3] - b[2]);
        if best_box.map_or(true, |x| area < x.0) {
            best_box = Some((area, th, b));
        }
    }
    let mut push = |th: f64, b: [f64; 4]| {
        let (hw, hh) = (0.5 * (b[1] - b[0]), 0.5 * (b[3] - b[2]));
        if hw > 0.0 && hh > 0.0 {
            let (s, c) = th.sin_cos();
            let (mx, my) = (0.5 * (b[0] + b[1]), 0.5 * (b[2] + b[3]));
            starts.push(([mx * c - my * s, mx * s + my * c], th, hw, hh));
        }
    };
    let (_, thb, bb) = best_box.unwrap();
    if let Some((_, th, [px, py])) = best_peaks {
        if px.is_some() || py.is_some() {
            // A side pair without a sharp pile-up takes its extent from the percentile box at
            // that rotation.
            let (s, c) = th.sin_cos();
            for (i, q) in small.iter().enumerate() {
                xs[i] = q[0] * c + q[1] * s;
                ys[i] = -q[0] * s + q[1] * c;
            }
            xs.sort_by(|a, b| a.total_cmp(b));
            ys.sort_by(|a, b| a.total_cmp(b));
            let k = |f: f64| ((small.len() - 1) as f64 * f).round() as usize;
            let (x, y) = (px.unwrap_or((xs[k(0.02)], xs[k(0.98)])), py.unwrap_or((ys[k(0.02)], ys[k(0.98)])));
            push(th, [x.0, x.1, y.0, y.1]);
        }
    }
    push(thb, bb);
    if starts.is_empty() {
        return Err(FitError::Degenerate("the points lie on one line".into()));
    }
    let model = |par: &[f64], q: V2| -> f64 {
        let (s, c) = par[2].sin_cos();
        let d = [q[0] - par[0], q[1] - par[1]];
        rrect_sdf([d[0] * c + d[1] * s, -d[0] * s + d[1] * c], par[3].abs(), par[4].abs(), par[5])
    };
    let h = [1e-7 * ext, 1e-7 * ext, 1e-7, 1e-7 * ext, 1e-7 * ext, 1e-7 * ext];
    let mut best: Option<(f64, Vec<f64>)> = None;
    for &(centre0, th0, hw0, hh0) in &starts {
        for frac in [0.02, 0.15, 0.35, 0.6, 0.95] {
            let mut par = vec![centre0[0], centre0[1], th0, hw0, hh0, frac * hw0.min(hh0)];
            let rs = |par: &[f64], i: usize| model(par, small[i]);
            refine(&mut par, small.len(), &rs, &h, floor, 40);
            let rf = |par: &[f64], i: usize| model(par, p[i]);
            refine(&mut par, p.len(), &rf, &h, floor, 30);
            if !par.iter().all(|x| x.is_finite()) {
                continue;
            }
            // Mean absolute residual of the better 60% of the points ranks the candidates, plus a
            // quarter of that of the better 95%.
            let mut a: Vec<f64> = (0..p.len()).map(|i| rf(&par, i).abs()).collect();
            a.sort_by(|x, y| x.total_cmp(y));
            // The better 95% breaks ties between candidates that differ only at the corners,
            // which hold few of the points.
            let keep = (a.len() * 6 / 10).max(1);
            let most = (a.len() * 95 / 100).max(1);
            let score = a[..keep].iter().sum::<f64>() / keep as f64 + 0.25 * a[..most].iter().sum::<f64>() / most as f64;
            if best.as_ref().map_or(true, |b| score < b.0) {
                best = Some((score, par));
            }
        }
    }
    let Some((_, mut par)) = best else { return Err(FitError::NotConverged("the rounded-rectangle fit could not be solved".into())) };
    // Sharp corners: a small radius that explains no more points than none at all is dropped.
    if par[5].abs() > 0.0 {
        let mut sharp = par.clone();
        sharp[5] = 0.0;
        let res = |par: &[f64]| -> Vec<f64> { (0..p.len()).map(|i| model(par, p[i])).collect() };
        let (qr, _) = quality(&res(&par), points.len(), 0.0, floor);
        let (qs, _) = quality(&res(&sharp), points.len(), 0.0, floor);
        if qs.inliers as f64 >= 0.999 * qr.inliers as f64 && qs.inliers > 0 && qs.rms <= 1.05 * qr.rms.max(floor) {
            par = sharp;
        }
    }
    let (mut hw, mut hh) = (par[3].abs(), par[4].abs());
    let rad = par[5].clamp(0.0, hw.min(hh));
    let mut th = par[2];
    let r: Vec<f64> = (0..p.len()).map(|i| model(&par, p[i])).collect();
    let (mut q, inl) = quality(&r, points.len(), 0.0, floor);
    // Where each inlier sits: on which straight side or corner arc, and how far along it.
    let (sx, sy) = (hw - rad, hh - rad);
    let arc = 0.5 * std::f64::consts::PI * rad;
    let perim = 4.0 * (sx + sy) + 4.0 * arc;
    let quarter = sy + arc + sx;
    let (s, c) = th.sin_cos();
    const SIDE_BINS: usize = 20;
    const ARC_BINS: usize = 6;
    let mut side_seen = [[false; SIDE_BINS]; 4];
    let mut arc_seen = [[false; ARC_BINS]; 4];
    let mut along: Vec<(f64, f64)> = Vec::new();
    for ((x, _), res) in p.iter().zip(&inl).zip(&r).filter(|x| *x.0 .1) {
        let d = [x[0] - par[0], x[1] - par[1]];
        let l = [d[0] * c + d[1] * s, -d[0] * s + d[1] * c];
        let quad = match (l[0] >= 0.0, l[1] >= 0.0) {
            (true, true) => 0,
            (false, true) => 1,
            (false, false) => 2,
            (true, false) => 3,
        };
        let bin = |t: f64, n: usize| ((t * n as f64) as isize).clamp(0, n as isize - 1) as usize;
        // Fold into the first quadrant; run from the +x side up to the +y side.
        let (ax, ay) = (l[0].abs(), l[1].abs());
        let u = if ay <= sy && ax - sx >= ay - sy {
            side_seen[if l[0] >= 0.0 { 0 } else { 2 }][bin((l[1] + sy) / (2.0 * sy).max(1e-300), SIDE_BINS)] = true;
            ay
        } else if ax <= sx {
            side_seen[if l[1] >= 0.0 { 1 } else { 3 }][bin((l[0] + sx) / (2.0 * sx).max(1e-300), SIDE_BINS)] = true;
            sy + arc + (sx - ax)
        } else {
            let ang = (ay - sy).atan2(ax - sx);
            arc_seen[quad][bin(ang / std::f64::consts::FRAC_PI_2, ARC_BINS)] = true;
            sy + rad * ang
        };
        let u = u.clamp(0.0, quarter);
        // Odd quadrants run the other way round.
        let pos = if quad % 2 == 0 { quad as f64 * quarter + u } else { (quad + 1) as f64 * quarter - u };
        along.push((pos / perim.max(1e-300), *res));
    }
    q.coverage = occupied(along.iter().map(|a| a.0), 72);
    let share = |seen: &[bool]| seen.iter().filter(|&&x| x).count() as f64 / seen.len() as f64;
    let mut side_coverage = [share(&side_seen[0]), share(&side_seen[1]), share(&side_seen[2]), share(&side_seen[3])];
    let mut corner_coverage = [share(&arc_seen[0]), share(&arc_seen[1]), share(&arc_seen[2]), share(&arc_seen[3])];
    // Noise of the scan itself: how much each residual differs from the mean of its two
    // neighbours along the outline. A wrong shape leaves long runs of one sign, which this
    // ignores, so rms much above it means misfit, not noise.
    along.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Neighbours about 0.75 mm away: closer ones often lie on the same triangle of the scan and
    // tell nothing about its noise.
    let pitch = perim * q.coverage / along.len().max(1) as f64;
    let lag = ((0.75 / pitch.max(1e-9)).round() as usize).clamp(1, (along.len() / 8).max(1));
    let rough: Vec<f64> = (lag..along.len().saturating_sub(lag)).map(|i| along[i].1 - 0.5 * (along[i - lag].1 + along[i + lag].1)).collect();
    let noise = robust_sigma(&rough) / 1.5f64.sqrt();
    let mut runs = 1usize;
    for i in 1..along.len() {
        if (along[i].1 > 0.0) != (along[i - 1].1 > 0.0) {
            runs += 1;
        }
    }
    let sharp = rad <= (3.0 * q.sigma).max(0.05);
    if sharp {
        // A sharp corner has no arc: it is seen when both sides have points right up to it.
        let ends = |k: usize, top: bool| side_seen[k][if top { SIDE_BINS - 1 } else { 0 }];
        let seen = [ends(0, true) && ends(1, true), ends(1, false) && ends(2, true), ends(2, false) && ends(3, false), ends(3, true) && ends(0, false)];
        for k in 0..4 {
            corner_coverage[k] = if seen[k] { 1.0 } else { 0.0 };
        }
    }
    let corners_seen = corner_coverage.iter().filter(|&&c| c >= 0.5).count();
    if hh > hw {
        std::mem::swap(&mut hw, &mut hh);
        th += std::f64::consts::FRAC_PI_2;
        side_coverage.rotate_left(1);
        corner_coverage.rotate_left(1);
    }
    let mut deg = th.to_degrees().rem_euclid(180.0);
    if deg > 90.0 {
        deg -= 180.0;
    }
    let max_rms = o.max_rms.unwrap_or((4.0 * noise).max(0.002 * 2.0 * hh).max(0.05));
    let fit = RRectFit { centre: [par[0], par[1]], size: [2.0 * hw, 2.0 * hh], r: rad, rotation_deg: deg, corners_seen, side_coverage, corner_coverage, noise, sign_runs: runs, max_rms, q };
    if q.sigma > 0.04 * hh {
        return Err(FitError::Scattered { sigma: q.sigma, size: 2.0 * hh });
    }
    let frac = q.inliers as f64 / q.used.max(1) as f64;
    let names = ["+x", "+y", "-x", "-y"];
    let corner_names = ["+x+y", "-x+y", "-x-y", "+x-y"];
    // The gates speak of sides by the axis they face: the rectangle turned least from the axes.
    let aligned = fit.axis_aligned();
    let straight = if aligned.size[0] == fit.size[0] { [hh - rad, hw - rad, hh - rad, hw - rad] } else { [hw - rad, hh - rad, hw - rad, hh - rad] };
    let chosen = o.sides.is_some() || o.corners.is_some();
    let want_side = o.sides.unwrap_or([true; 4]);
    let need_inliers = if chosen { o.min_inlier_fraction.min(0.3) } else { o.min_inlier_fraction };
    let reason = if frac < need_inliers {
        Some(format!("only {:.0}% of the points agree with it (at least {:.0}% needed)", frac * 100.0, need_inliers * 100.0))
    } else if !chosen && q.coverage < o.min_coverage.unwrap_or(0.25) {
        Some(format!("the points cover only {:.0}% of its outline", q.coverage * 100.0))
    } else if let Some(k) = (0..4).find(|&k| want_side[k] && aligned.side_coverage[k] < o.min_side_coverage && straight[k] > 1.0) {
        Some(format!("its {} side has points along only {:.0}% of its length (at least {:.0}% needed): the outline is not this shape there, or the scan is missing{}", names[k], aligned.side_coverage[k] * 100.0, o.min_side_coverage * 100.0, if chosen { "" } else { ". If only some sides or corners matter, name them with sides= and corners=, or fit one corner with fit_corner" }))
    } else if let Some(k) = o.corners.and_then(|c| (0..4).find(|&k| c[k] && aligned.corner_coverage[k] < 0.5)) {
        Some(format!("its {} corner has no points ({}), so it is not measured", corner_names[k], if sharp { "a sharp corner needs both its sides to reach it" } else { "along half the arc" }))
    } else if o.corners.is_none() && corners_seen < 2 {
        Some(format!("only {corners_seen} of 4 corners have points ({}), so the corners are not measured", if sharp { "a sharp corner needs both its sides to reach it" } else { "along half the arc" }))
    } else if q.rms > max_rms {
        Some(format!("rms {:.3} mm is above {:.3} mm (the larger of 4 x the scan's own noise {:.3}, 0.2% of the width, 0.05): the outline is not a rounded rectangle to that accuracy", q.rms, max_rms, noise))
    } else {
        None
    };
    match reason {
        Some(reason) => Err(FitError::Rejected { reason, candidate: fit.summary() }),
        None => Ok(fit),
    }
}

impl RRectFit {
    /// The same rectangle described in the frame turned least from the axes (within 45
    /// degrees): `size[0]` is the extent nearest to X, and the sides and corners are in the
    /// order `+x, +y, -x, -y` and `+x+y, -x+y, -x-y, +x-y` of that frame.
    pub fn axis_aligned(&self) -> RRectFit {
        let mut f = self.clone();
        f.rotation_deg = (f.rotation_deg + 180.0).rem_euclid(360.0) - 180.0;
        while f.rotation_deg.abs() > 45.0 {
            let up = f.rotation_deg < 0.0;
            f.rotation_deg += if up { 90.0 } else { -90.0 };
            f.size = [f.size[1], f.size[0]];
            let turn = |a: [f64; 4]| if up { [a[1], a[2], a[3], a[0]] } else { [a[3], a[0], a[1], a[2]] };
            f.side_coverage = turn(f.side_coverage);
            f.corner_coverage = turn(f.corner_coverage);
        }
        f
    }

    /// One line with the numbers, for messages.
    pub fn summary(&self) -> String {
        let pc = |v: &[f64; 4]| format!("{:.0}/{:.0}/{:.0}/{:.0}%", v[0] * 100.0, v[1] * 100.0, v[2] * 100.0, v[3] * 100.0);
        format!(
            "{:.2} x {:.2} mm, r {:.2}, centre [{:.2}, {:.2}], turned {:.2} deg; rms {:.3} (noise {:.3}), coverage {:.0}%, sides +x/+y/-x/-y {}, corners {}, {} of {} points",
            self.size[0],
            self.size[1],
            self.r,
            self.centre[0],
            self.centre[1],
            self.rotation_deg,
            self.q.rms,
            self.noise,
            self.q.coverage * 100.0,
            pc(&self.side_coverage),
            pc(&self.corner_coverage),
            self.q.inliers,
            self.q.used
        )
    }
}

// ---------------------------------------------------------------- polynomial

#[derive(Clone, Debug, PartialEq)]
pub struct PolyFit {
    /// `y = coeffs[0] + coeffs[1] x + coeffs[2] x^2 + ...`
    pub coeffs: Vec<f64>,
    /// Range of x that has inliers.
    pub x_range: [f64; 2],
    pub q: Quality,
}

impl PolyFit {
    pub fn eval(&self, x: f64) -> f64 {
        self.coeffs.iter().rev().fold(0.0, |acc, c| acc * x + c)
    }
}

/// Polynomial `y(x)` of the given degree through 2D points; residuals are measured along y.
/// Coverage is the share of the inliers' x range (50 bins) that has inliers.
pub fn fit_poly(points: &[V2], degree: usize, o: &FitOptions) -> Result<PolyFit, FitError> {
    let all: Vec<V2> = points.iter().copied().filter(|q| q[0].is_finite() && q[1].is_finite()).collect();
    let p = stride(&all, o.max_points);
    let k = degree + 1;
    if degree > 12 {
        return Err(FitError::Degenerate("the degree is limited to 12".into()));
    }
    if p.len() < k + 1 {
        return Err(FitError::TooFewPoints { have: p.len(), need: k + 1 });
    }
    let (x0, x1) = p.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, q| (m.0.min(q[0]), m.1.max(q[0])));
    if !(x1 > x0) {
        return Err(FitError::Degenerate("all points share one x".into()));
    }
    let (y0, y1) = p.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, q| (m.0.min(q[1]), m.1.max(q[1])));
    let floor = floor_of((x1 - x0) + (y1 - y0)).max(o.sigma_floor);
    // Work in t = (x - mid) / half, which keeps the powers well scaled.
    let (xm, xh) = (0.5 * (x0 + x1), 0.5 * (x1 - x0));
    let t: Vec<f64> = p.iter().map(|q| (q[0] - xm) / xh).collect();
    let eval = |c: &[f64], t: f64| c.iter().rev().fold(0.0, |acc, c| acc * t + c);
    let solve_w = |w: &dyn Fn(usize) -> f64, idx: &mut dyn Iterator<Item = usize>| -> Option<Vec<f64>> {
        let mut a = vec![0.0; k * k];
        let mut b = vec![0.0; k];
        let mut pw = vec![0.0; k];
        for i in idx {
            let wi = w(i);
            if wi == 0.0 {
                continue;
            }
            let mut x = 1.0;
            for e in pw.iter_mut() {
                *e = x;
                x *= t[i];
            }
            for r in 0..k {
                b[r] += wi * pw[r] * p[i][1];
                for c in 0..k {
                    a[r * k + c] += wi * pw[r] * pw[c];
                }
            }
        }
        solve(&mut a, &mut b, k).then_some(b)
    };
    // Least median of squares over exact fits through degree + 1 points.
    let n = p.len();
    let mut rng = Rng(o.seed);
    let probe: Vec<usize> = (0..n.min(1000)).map(|i| i * n / n.min(1000)).collect();
    let mut best: Option<(f64, Vec<f64>)> = None;
    let mut res = vec![0.0; probe.len()];
    for _ in 0..200 {
        let pick: Vec<usize> = (0..k).map(|_| rng.below(n)).collect();
        let Some(c) = solve_w(&|_| 1.0, &mut pick.iter().copied()) else { continue };
        for (r, &i) in res.iter_mut().zip(&probe) {
            *r = (eval(&c, t[i]) - p[i][1]).abs();
        }
        let m = median(&mut res);
        if best.as_ref().map_or(true, |b| m < b.0) {
            best = Some((m, c));
        }
    }
    let Some((_, mut c)) = best else { return Err(FitError::Degenerate("the points do not determine the polynomial".into())) };
    for _ in 0..30 {
        let r: Vec<f64> = (0..n).map(|i| eval(&c, t[i]) - p[i][1]).collect();
        let w = tukey_weights(&r, robust_sigma(&r).max(floor));
        let Some(c2) = solve_w(&|i| w[i], &mut (0..n)) else { break };
        let moved: f64 = c2.iter().zip(&c).map(|(a, b)| (a - b).abs()).sum();
        c = c2;
        if moved < 1e-13 * (y1 - y0).max(1e-300) {
            break;
        }
    }
    let r: Vec<f64> = (0..n).map(|i| eval(&c, t[i]) - p[i][1]).collect();
    let (mut q, inl) = quality(&r, points.len(), 0.0, floor);
    let xs: Vec<f64> = p.iter().zip(&inl).filter(|x| *x.1).map(|x| x.0[0]).collect();
    let (lo, hi) = xs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, &x| (m.0.min(x), m.1.max(x)));
    if !(hi > lo) {
        return Err(FitError::Degenerate("the inliers share one x".into()));
    }
    q.coverage = occupied(xs.iter().map(|x| (x - lo) / (hi - lo)), 50);
    if q.sigma > 0.05 * ((x1 - x0) + (y1 - y0)) {
        return Err(FitError::Scattered { sigma: q.sigma, size: (x1 - x0) + (y1 - y0) });
    }
    check(&q, o, 0.0, "the curve's length")?;
    // Back to powers of x: expand sum c_j ((x - xm) / xh)^j.
    let mut out = vec![0.0; k];
    let mut pow = vec![0.0; k]; // coefficients of ((x - xm) / xh)^j in x
    pow[0] = 1.0;
    for cj in c.iter() {
        for (o, pw) in out.iter_mut().zip(&pow) {
            *o += cj * pw;
        }
        // Multiply by (x - xm) / xh.
        let mut next = vec![0.0; k];
        for e in 0..k {
            next[e] += -xm / xh * pow[e];
            if e + 1 < k {
                next[e + 1] += pow[e] / xh;
            }
        }
        pow = next;
    }
    Ok(PolyFit { coeffs: out, x_range: [lo, hi], q })
}

// ---------------------------------------------------------------- patch

/// A smooth height grid `z(x, y)`, ready for the language's `patch(grid, thickness)`.
#[derive(Clone, Debug, PartialEq)]
pub struct PatchFit {
    /// `grid[j][i]` is the point at column `i` (x) and row `j` (y).
    pub grid: Vec<Vec<V3>>,
    pub nx: usize,
    pub ny: usize,
    pub q: Quality,
}

/// Fits a smooth `nx` by `ny` grid of heights over the box `[lo, hi]` in x and y.
///
/// Each grid point takes the height of a robust local plane through the points within one
/// cell spacing of it (reweighted with Tukey's biweight), so noise is averaged and stray points
/// are ignored, but the surface is not forced into any global shape. A grid point with fewer
/// than six points in reach has no height: the fit then fails with the coverage found, because
/// a patch must not invent surface over a hole. Coverage is the share of grid points with data.
pub fn fit_patch(points: &[V3], lo: V2, hi: V2, nx: usize, ny: usize, o: &FitOptions) -> Result<PatchFit, FitError> {
    if nx < 2 || ny < 2 || nx > 512 || ny > 512 {
        return Err(FitError::Degenerate("the grid must have 2 to 512 points each way".into()));
    }
    if !(hi[0] > lo[0] && hi[1] > lo[1]) {
        return Err(FitError::Degenerate("the box has no area".into()));
    }
    let (dx, dy) = ((hi[0] - lo[0]) / (nx - 1) as f64, (hi[1] - lo[1]) / (ny - 1) as f64);
    let reach = dx.max(dy);
    let all: Vec<V3> = finite3(points).into_iter().filter(|q| q[0] >= lo[0] - reach && q[0] <= hi[0] + reach && q[1] >= lo[1] - reach && q[1] <= hi[1] + reach).collect();
    let p = stride(&all, o.max_points.max(nx * ny * 40));
    if p.len() < 6 {
        return Err(FitError::TooFewPoints { have: p.len(), need: 6 });
    }
    // Bucket the points by the grid point nearest to them.
    let mut cells: Vec<Vec<u32>> = vec![Vec::new(); nx * ny];
    for (i, q) in p.iter().enumerate() {
        let cx = (((q[0] - lo[0]) / dx).round() as isize).clamp(0, nx as isize - 1) as usize;
        let cy = (((q[1] - lo[1]) / dy).round() as isize).clamp(0, ny as isize - 1) as usize;
        cells[cy * nx + cx].push(i as u32);
    }
    let zext = p.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, q| (m.0.min(q[2]), m.1.max(q[2])));
    let floor = floor_of(reach + (zext.1 - zext.0)).max(o.sigma_floor);
    let mut grid = vec![vec![[0.0; 3]; nx]; ny];
    let mut missing = 0usize;
    let mut residuals: Vec<f64> = Vec::new();
    for j in 0..ny {
        for i in 0..nx {
            let g = [lo[0] + dx * i as f64, lo[1] + dy * j as f64];
            let mut near: Vec<V3> = Vec::new();
            for cj in j.saturating_sub(1)..(j + 2).min(ny) {
                for ci in i.saturating_sub(1)..(i + 2).min(nx) {
                    for &k in &cells[cj * nx + ci] {
                        let q = p[k as usize];
                        if (q[0] - g[0]).powi(2) + (q[1] - g[1]).powi(2) <= reach * reach {
                            near.push([q[0] - g[0], q[1] - g[1], q[2]]);
                        }
                    }
                }
            }
            if near.len() < 6 {
                missing += 1;
                grid[j][i] = [g[0], g[1], f64::NAN];
                continue;
            }
            // z = a + b x + c y, reweighted; start from the median height.
            let mut zs: Vec<f64> = near.iter().map(|q| q[2]).collect();
            let mut c = [median(&mut zs), 0.0, 0.0];
            for _ in 0..12 {
                let r: Vec<f64> = near.iter().map(|q| c[0] + c[1] * q[0] + c[2] * q[1] - q[2]).collect();
                let w = tukey_weights(&r, robust_sigma(&r).max(floor));
                let mut a = vec![0.0; 9];
                let mut b = vec![0.0; 3];
                for (q, w) in near.iter().zip(&w) {
                    // Nearer points count more, so the grid point follows local shape.
                    let d2 = (q[0] * q[0] + q[1] * q[1]) / (reach * reach);
                    let w = w * (1.0 - d2).max(0.05);
                    let row = [1.0, q[0], q[1]];
                    for x in 0..3 {
                        b[x] += w * row[x] * q[2];
                        for y in 0..3 {
                            a[x * 3 + y] += w * row[x] * row[y];
                        }
                    }
                }
                if !solve(&mut a, &mut b, 3) {
                    break;
                }
                let moved = (b[0] - c[0]).abs();
                c = [b[0], b[1], b[2]];
                if moved < 1e-12 {
                    break;
                }
            }
            grid[j][i] = [g[0], g[1], c[0]];
            // Residuals of the points that belong to this grid point.
            for &k in &cells[j * nx + i] {
                let q = p[k as usize];
                residuals.push(c[0] + c[1] * (q[0] - g[0]) + c[2] * (q[1] - g[1]) - q[2]);
            }
        }
    }
    let coverage = 1.0 - missing as f64 / (nx * ny) as f64;
    let (mut q, _) = quality(&residuals, points.len(), coverage, floor);
    q.used = p.len();
    if missing > 0 {
        return Err(FitError::LowCoverage { coverage, need: 1.0, what: "the patch's grid (the rest is a hole in the data)" });
    }
    check(&q, o, 1.0, "the patch's grid")?;
    Ok(PatchFit { grid, nx, ny, q })
}

// ---------------------------------------------------------------- one corner

/// Two straight sides joined by an arc.
#[derive(Clone, Debug, PartialEq)]
pub struct CornerFit {
    /// Radius of the arc; 0 for a sharp corner.
    pub r: f64,
    /// Centre of the arc (the apex itself for a sharp corner).
    pub centre: V2,
    /// Where the two sides would meet if they ran on.
    pub apex: V2,
    /// Unit directions of the two sides, each pointing away from the apex.
    pub dirs: [V2; 2],
    /// Angle between the sides, degrees (90 for a square corner).
    pub angle_deg: f64,
    /// Length of each side that has points, from the end of the arc.
    pub side_length: [f64; 2],
    /// `coverage` is the share of the arc (6 bins) that has points; 1 for a sharp corner whose
    /// sides both reach the apex.
    pub q: Quality,
}

impl CornerFit {
    pub fn summary(&self) -> String {
        format!(
            "r {:.2}, arc centre [{:.2}, {:.2}], apex [{:.2}, {:.2}], sides {:.1} deg apart with points along {:.2} and {:.2} mm; rms {:.3}, arc coverage {:.0}%, {} of {} points",
            self.r, self.centre[0], self.centre[1], self.apex[0], self.apex[1], self.angle_deg, self.side_length[0], self.side_length[1], self.q.rms, self.q.coverage * 100.0, self.q.inliers, self.q.used
        )
    }
}

/// One rounded corner through 2D points: two straight sides and the arc that joins them
/// tangentially. For outlines that are not a whole rounded rectangle, or scans with holes.
///
/// The two sides are found first (the line most points agree on, then the line most of the
/// remaining points agree on), then the radius and both lines are refined together, ignoring
/// outliers. Refused unless both sides have points beyond the arc, the arc has points along at
/// least half its length (or, for a sharp corner, both sides reach the apex), and the rms is
/// at most the larger of 0.05 mm, 2% of the radius and 0.2% of the points' extent.
pub fn fit_corner(points: &[V2], o: &FitOptions) -> Result<CornerFit, FitError> {
    let all: Vec<V2> = points.iter().copied().filter(|q| q[0].is_finite() && q[1].is_finite()).collect();
    let p = stride(&all, o.max_points.min(50_000));
    if p.len() < 12 {
        return Err(FitError::TooFewPoints { have: p.len(), need: 12 });
    }
    let ext = extent2(&p);
    if !(ext > 0.0) {
        return Err(FitError::Degenerate("all points coincide".into()));
    }
    let floor = floor_of(ext).max(o.sigma_floor);
    // The two sides: the straight line most points lie on, then the one most of the others
    // lie on. Found by trying lines through pairs of points; the fit below makes them exact.
    struct Side2 {
        point: V2,
        dir: V2,
    }
    let tol = (0.01 * ext).max(4.0 * floor);
    let small = stride(&p, 1500);
    let off = |l: &Side2, q: &V2| ((q[0] - l.point[0]) * l.dir[1] - (q[1] - l.point[1]) * l.dir[0]).abs();
    let best_line = |pts: &[V2], seed: u64| -> Option<(Side2, usize)> {
        if pts.len() < 2 {
            return None;
        }
        let mut rng = Rng(seed);
        let mut best: Option<(Side2, usize)> = None;
        for _ in 0..400 {
            let (a, b) = (pts[((rng.f() * pts.len() as f64) as usize).min(pts.len() - 1)], pts[((rng.f() * pts.len() as f64) as usize).min(pts.len() - 1)]);
            let d = [b[0] - a[0], b[1] - a[1]];
            let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
            if len < 0.1 * ext {
                continue;
            }
            let l = Side2 { point: a, dir: [d[0] / len, d[1] / len] };
            let n = pts.iter().filter(|q| off(&l, q) <= tol).count();
            if best.as_ref().map_or(true, |b| n > b.1) {
                best = Some((l, n));
            }
        }
        // centre it on its own points
        best.map(|(mut l, n)| {
            let on: Vec<V2> = pts.iter().copied().filter(|q| off(&l, q) <= tol).collect();
            let m = on.iter().fold([0.0, 0.0], |m, q| [m[0] + q[0] / on.len() as f64, m[1] + q[1] / on.len() as f64]);
            let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
            for q in &on {
                let (x, y) = (q[0] - m[0], q[1] - m[1]);
                sxx += x * x;
                sxy += x * y;
                syy += y * y;
            }
            let th = 0.5 * (2.0 * sxy).atan2(sxx - syy);
            l = Side2 { point: m, dir: [th.cos(), th.sin()] };
            (l, n)
        })
    };
    let Some((l1, _)) = best_line(&small, o.seed) else { return Err(FitError::Degenerate("no two points apart".into())) };
    let rest: Vec<V2> = small.iter().copied().filter(|q| off(&l1, q) > 2.0 * tol).collect();
    let second = best_line(&rest, o.seed + 1);
    let Some((l2, n2)) = second else {
        return Err(FitError::Rejected { reason: "the points lie on one straight line: there is no second side".into(), candidate: String::new() });
    };
    if n2 < 5 || rest.len() < 6 {
        return Err(FitError::Rejected { reason: "the points lie on one straight line: there is no second side".into(), candidate: String::new() });
    }
    let (d1, d2) = ([l1.dir[0], l1.dir[1]], [l2.dir[0], l2.dir[1]]);
    let cr = d1[0] * d2[1] - d1[1] * d2[0];
    if cr.abs() < 10f64.to_radians().sin() {
        return Err(FitError::Rejected { reason: "the two straightest runs of points are parallel: this is not one corner (narrow in= to a single corner)".into(), candidate: String::new() });
    }
    // apex: l1.point + a d1 = l2.point + b d2
    let w = [l2.point[0] - l1.point[0], l2.point[1] - l1.point[1]];
    let a = (w[0] * d2[1] - w[1] * d2[0]) / cr;
    let apex = [l1.point[0] + a * d1[0], l1.point[1] + a * d1[1]];
    // each side points from the apex towards where its points are
    let toward = |l: &Side2, d: V2| -> f64 { if (l.point[0] - apex[0]) * d[0] + (l.point[1] - apex[1]) * d[1] >= 0.0 { 1.0 } else { -1.0 } };
    let (s1, s2) = (toward(&l1, d1), toward(&l2, d2));
    let (t1, t2) = ((s1 * d1[1]).atan2(s1 * d1[0]), (s2 * d2[1]).atan2(s2 * d2[0]));
    // par: apex x, apex y, angle of side 1, angle of side 2, radius
    let model = |par: &[f64], q: V2| -> f64 {
        let (u1, u2) = ([par[2].cos(), par[2].sin()], [par[3].cos(), par[3].sin()]);
        let v = [q[0] - par[0], q[1] - par[1]];
        let c = (u1[0] * u2[0] + u1[1] * u2[1]).clamp(-1.0, 1.0);
        let half = 0.5 * c.acos();
        let r = par[4].abs();
        let len = r / half.tan().max(1e-12);
        // normals of each side towards the inside of the corner
        let inward = |u: V2, other: V2| -> V2 {
            let n = [-u[1], u[0]];
            if n[0] * other[0] + n[1] * other[1] >= 0.0 {
                n
            } else {
                [-n[0], -n[1]]
            }
        };
        let (m1, m2) = (inward(u1, u2), inward(u2, u1));
        let (a1, a2) = (v[0] * u1[0] + v[1] * u1[1], v[0] * u2[0] + v[1] * u2[1]);
        let (e1, e2) = (v[0] * m1[0] + v[1] * m1[1], v[0] * m2[0] + v[1] * m2[1]);
        let mut best = f64::INFINITY;
        let mut take = |x: f64| {
            if x.abs() < best.abs() {
                best = x;
            }
        };
        if a1 >= len {
            take(-e1);
        }
        if a2 >= len {
            take(-e2);
        }
        if a1 < len || a2 < len {
            if r > 0.0 {
                let b = [u1[0] + u2[0], u1[1] + u2[1]];
                let bl = (b[0] * b[0] + b[1] * b[1]).sqrt().max(1e-12);
                let dist = r / half.sin().max(1e-12);
                let cc = [dist * b[0] / bl, dist * b[1] / bl];
                take(((v[0] - cc[0]).powi(2) + (v[1] - cc[1]).powi(2)).sqrt() - r);
            } else {
                // sharp: beyond the apex the nearest point of the corner is the apex itself
                take(if a1 < 0.0 && a2 < 0.0 { (v[0] * v[0] + v[1] * v[1]).sqrt() } else if a1.abs() < a2.abs() { -e2 } else { -e1 });
            }
        }
        best
    };
    let h = [1e-7 * ext, 1e-7 * ext, 1e-7, 1e-7, 1e-7 * ext];
    let mut best: Option<(f64, Vec<f64>)> = None;
    for frac in [0.0, 0.01, 0.03, 0.08, 0.2, 0.45, 0.9] {
        let mut par = vec![apex[0], apex[1], t1, t2, frac * ext];
        if frac == 0.0 {
            // sharp: the two lines alone
            let mut four = par[..4].to_vec();
            let rf = |q: &[f64], i: usize| model(&[q[0], q[1], q[2], q[3], 0.0], p[i]);
            refine(&mut four, p.len(), &rf, &h[..4], floor, 30);
            par[..4].copy_from_slice(&four);
        } else {
            let rs = |par: &[f64], i: usize| model(par, small[i]);
            refine(&mut par, small.len(), &rs, &h, floor, 40);
            let rf = |par: &[f64], i: usize| model(par, p[i]);
            refine(&mut par, p.len(), &rf, &h, floor, 30);
        }
        if !par.iter().all(|x| x.is_finite()) {
            continue;
        }
        let mut res: Vec<f64> = p.iter().map(|q| model(&par, *q).abs()).collect();
        res.sort_by(|x, y| x.total_cmp(y));
        let keep = (res.len() * 6 / 10).max(1);
        let most = (res.len() * 95 / 100).max(1);
        let score = res[..keep].iter().sum::<f64>() / keep as f64 + 0.25 * res[..most].iter().sum::<f64>() / most as f64;
        // the sharp corner comes first and stays unless an arc is clearly better
        if best.as_ref().map_or(true, |b| score < 0.9 * b.0 - 1e-12) {
            best = Some((score, par));
        }
    }
    let Some((_, par)) = best else { return Err(FitError::NotConverged("the corner fit could not be solved".into())) };
    let res: Vec<f64> = p.iter().map(|q| model(&par, *q)).collect();
    let (mut q, inl) = quality(&res, points.len(), 0.0, floor);
    let (u1, u2) = ([par[2].cos(), par[2].sin()], [par[3].cos(), par[3].sin()]);
    let c = (u1[0] * u2[0] + u1[1] * u2[1]).clamp(-1.0, 1.0);
    let half = 0.5 * c.acos();
    let mut r = par[4].abs();
    let sharp = r <= (3.0 * q.sigma).max(0.05);
    let len = r / half.tan().max(1e-12);
    let b = [u1[0] + u2[0], u1[1] + u2[1]];
    let bl = (b[0] * b[0] + b[1] * b[1]).sqrt().max(1e-12);
    let dist = r / half.sin().max(1e-12);
    let centre = [par[0] + dist * b[0] / bl, par[1] + dist * b[1] / bl];
    // the arc runs between the two tangent points: an angle of pi - 2 half about its centre
    let sweep = std::f64::consts::PI - 2.0 * half;
    let start = [par[0] + len * u1[0] - centre[0], par[1] + len * u1[1] - centre[1]];
    let mut arc = [false; 6];
    let (mut reach1, mut reach2, mut near1, mut near2) = (0.0f64, 0.0f64, f64::INFINITY, f64::INFINITY);
    let (mut n1, mut n2) = (0usize, 0usize);
    for (pt, _) in p.iter().zip(&inl).filter(|x| *x.1) {
        let v = [pt[0] - par[0], pt[1] - par[1]];
        let (a1, a2) = (v[0] * u1[0] + v[1] * u1[1], v[0] * u2[0] + v[1] * u2[1]);
        let on1 = a1 >= len && (a2 < len || (v[0] * -u1[1] + v[1] * u1[0]).abs() < (v[0] * -u2[1] + v[1] * u2[0]).abs());
        let on2 = !on1 && a2 >= len;
        if on1 {
            reach1 = reach1.max(a1 - len);
            near1 = near1.min(a1 - len);
            n1 += 1;
        } else if on2 {
            reach2 = reach2.max(a2 - len);
            near2 = near2.min(a2 - len);
            n2 += 1;
        } else if r > 0.0 && sweep > 0.0 {
            let w = [pt[0] - centre[0], pt[1] - centre[1]];
            let ang = ((start[0] * w[0] + start[1] * w[1]) / ((start[0] * start[0] + start[1] * start[1]).sqrt() * (w[0] * w[0] + w[1] * w[1]).sqrt()).max(1e-300)).clamp(-1.0, 1.0).acos();
            arc[((ang / sweep * 6.0) as usize).min(5)] = true;
        }
    }
    let close = (0.02 * ext).max(0.5).max(3.0 * q.sigma);
    q.coverage = if sharp { if near1 <= close && near2 <= close { 1.0 } else { 0.0 } } else { arc.iter().filter(|&&x| x).count() as f64 / 6.0 };
    if sharp {
        r = 0.0;
    }
    let fit = CornerFit { r, centre: if sharp { [par[0], par[1]] } else { centre }, apex: [par[0], par[1]], dirs: [u1, u2], angle_deg: (2.0 * half).to_degrees(), side_length: [reach1, reach2], q };
    let frac = q.inliers as f64 / q.used.max(1) as f64;
    let max_rms = o.max_rms.unwrap_or(0.05f64.max(0.02 * r).max(0.002 * ext));
    let need_side = (0.25 * r).max(0.5).min(0.2 * ext);
    let reason = if frac < o.min_inlier_fraction {
        Some(format!("only {:.0}% of the points agree with it (at least {:.0}% needed)", frac * 100.0, o.min_inlier_fraction * 100.0))
    } else if n1 < 5 || n2 < 5 || reach1 < need_side || reach2 < need_side {
        Some(format!("a side has points along only {:.2} mm beyond the arc (at least {:.2} needed): widen in= so both straight sides are in it", reach1.min(reach2), need_side))
    } else if q.coverage < o.min_coverage.unwrap_or(0.5) {
        Some(if sharp { "the corner looks sharp, but the sides do not both reach it: the corner itself has no points".to_string() } else { format!("the arc has points along only {:.0}% of its length (at least {:.0}% needed)", q.coverage * 100.0, o.min_coverage.unwrap_or(0.5) * 100.0) })
    } else if q.rms > max_rms {
        Some(format!("rms {:.3} mm is above {:.3} mm: this is not two straight sides joined by one arc to that accuracy", q.rms, max_rms))
    } else {
        None
    };
    match reason {
        Some(reason) => Err(FitError::Rejected { reason, candidate: fit.summary() }),
        None => Ok(fit),
    }
}
