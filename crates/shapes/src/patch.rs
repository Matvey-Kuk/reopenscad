//! `patch(grid, thickness)`: a smooth surface through a grid of points,
//! given a thickness.
//!
//! # The surface
//!
//! `grid[i][j]` is a rectangular grid of points (at least 2 x 2). The
//! surface is bicubic and C1, passes through every grid point, and reduces
//! to the plain C1 cubic (Catmull-Rom with slopes from the three nearest
//! points) along every row and column. The spacing of the parameters
//! follows the average distance between neighbouring rows and columns, so
//! unevenly spaced grids do not wobble.
//!
//! # The solid
//!
//! The surface is one face of the solid; the other is the surface moved
//! by `thickness` along its normal. The normal is `rows x columns`: for a
//! grid whose rows run along X and columns along Y it points to +Z. A
//! negative thickness goes the other way. The four sides are ruled
//! between the two faces.
//!
//! # When it is refused
//!
//! Moving a surface along its normal folds it where the distance exceeds
//! its radius of curvature on the hollow side. That is tested at every
//! vertex from the exact second derivatives of the surface, and again on
//! the finished facets (no facet of the moved face may be turned over),
//! and the whole solid goes through the exact self-intersection test.

use crate::error::{finite, Result, ShapeError};
use crate::selfx::refuse_crossing;
use crate::shape2d::fmt_num;
use crate::skin::Skin;
use crate::tess::Tess;
use crate::transform::V3;
use crate::v3::*;
use reopenscad_geom::mesh::SourceId;
use reopenscad_geom::Mesh;

/// Weights of the points `k - 1 ..= k + 2` for the value, the first and
/// the second derivative of the C1 cubic at `s` (0..1) within span `k`.
fn cardinal(knots: &[f64], k: usize, s: f64) -> [[f64; 4]; 3] {
    let n = knots.len();
    let h = knots[k + 1] - knots[k];
    // slope at knot `i` as weights on slots (slot = point index - (k - 1))
    let slope = |i: usize| -> [f64; 4] {
        let mut w = [0.0; 4];
        let mut put = |point: usize, v: f64| w[point + 1 - k] += v;
        let hh = |a: usize| knots[a + 1] - knots[a];
        // d(a) = (P[a + 1] - P[a]) / h[a], scaled by `f`
        let mut d = |a: usize, f: f64| {
            put(a + 1, f / hh(a));
            put(a, -f / hh(a));
        };
        if n == 2 {
            d(0, 1.0);
        } else if i == 0 {
            let (h0, h1) = (hh(0), hh(1));
            d(0, (2.0 * h0 + h1) / (h0 + h1));
            d(1, -h0 / (h0 + h1));
        } else if i == n - 1 {
            let (ha, hb) = (hh(n - 2), hh(n - 3));
            d(n - 2, (2.0 * ha + hb) / (ha + hb));
            d(n - 3, -ha / (ha + hb));
        } else {
            let (h0, h1) = (hh(i - 1), hh(i));
            d(i - 1, h1 / (h0 + h1));
            d(i, h0 / (h0 + h1));
        }
        w
    };
    let (m0, m1) = (slope(k), slope(k + 1));
    let (s2, s3) = (s * s, s * s * s);
    // value, d/ds, d2/ds2 of the four Hermite functions
    let basis = [
        [2.0 * s3 - 3.0 * s2 + 1.0, s3 - 2.0 * s2 + s, -2.0 * s3 + 3.0 * s2, s3 - s2],
        [6.0 * s2 - 6.0 * s, 3.0 * s2 - 4.0 * s + 1.0, -6.0 * s2 + 6.0 * s, 3.0 * s2 - 2.0 * s],
        [12.0 * s - 6.0, 6.0 * s - 4.0, -12.0 * s + 6.0, 6.0 * s - 2.0],
    ];
    let mut out = [[0.0; 4]; 3];
    for (order, b) in basis.iter().enumerate() {
        let scale = h.powi(-(order as i32));
        for slot in 0..4 {
            let mut v = b[1] * h * m0[slot] + b[3] * h * m1[slot];
            if slot == 1 {
                v += b[0];
            }
            if slot == 2 {
                v += b[2];
            }
            out[order][slot] = v * scale;
        }
    }
    out
}

struct Surface<'a> {
    grid: &'a [Vec<V3>],
    ku: Vec<f64>,
    kv: Vec<f64>,
}

impl Surface<'_> {
    /// `[S, Su, Sv, Suu, Suv, Svv]`
    fn at(&self, i: usize, su: f64, j: usize, sv: f64) -> [V3; 6] {
        let (wu, wv) = (cardinal(&self.ku, i, su), cardinal(&self.kv, j, sv));
        let mut out = [[0.0; 3]; 6];
        for a in 0..4 {
            let Some(row) = (i + a).checked_sub(1).and_then(|r| self.grid.get(r)) else { continue };
            for b in 0..4 {
                let Some(p) = (j + b).checked_sub(1).and_then(|c| row.get(c)) else { continue };
                let w = [wu[0][a] * wv[0][b], wu[1][a] * wv[0][b], wu[0][a] * wv[1][b], wu[2][a] * wv[0][b], wu[1][a] * wv[1][b], wu[0][a] * wv[2][b]];
                for (o, wk) in out.iter_mut().zip(w) {
                    if wk != 0.0 {
                        *o = axpy(*o, *p, wk);
                    }
                }
            }
        }
        out
    }
}

/// `patch(grid, thickness)`. See the module documentation.
pub fn patch(grid: &[Vec<V3>], thickness: f64, tess: &Tess, src: SourceId) -> Result<Mesh> {
    finite("patch thickness", thickness)?;
    if thickness == 0.0 {
        return Err(ShapeError::param("patch thickness must not be 0: a surface without thickness is not a solid"));
    }
    let rows = grid.len();
    let cols = grid.first().map_or(0, |r| r.len());
    if rows < 2 || cols < 2 {
        return Err(ShapeError::param(format!("patch needs a grid of at least 2 x 2 points, got {rows} x {cols}")));
    }
    for (i, r) in grid.iter().enumerate() {
        if r.len() != cols {
            return Err(ShapeError::param(format!(
                "patch needs a rectangular grid: row 1 has {cols} points and row {} has {}",
                i + 1,
                r.len()
            )));
        }
        for p in r {
            for v in p {
                finite("patch grid coordinate", *v)?;
            }
        }
    }
    // parameter spacing: the average distance between neighbouring rows / columns
    let mut ku = vec![0.0f64];
    for i in 1..rows {
        let d: f64 = (0..cols).map(|j| len(sub(grid[i][j], grid[i - 1][j]))).sum::<f64>() / cols as f64;
        if !(d > 0.0) {
            return Err(ShapeError::geometry(format!("patch: rows {i} and {} of the grid are the same", i + 1)));
        }
        ku.push(ku[i - 1] + d);
    }
    let mut kv = vec![0.0f64];
    for j in 1..cols {
        let d: f64 = (0..rows).map(|i| len(sub(grid[i][j], grid[i][j - 1]))).sum::<f64>() / rows as f64;
        if !(d > 0.0) {
            return Err(ShapeError::geometry(format!("patch: columns {j} and {} of the grid are the same", j + 1)));
        }
        kv.push(kv[j - 1] + d);
    }
    let surf = Surface { grid, ku, kv };
    // steps per span from how much the surface bends there
    const PROBE: usize = 4;
    let mut bend_u = vec![0.0f64; rows - 1];
    let mut bend_v = vec![0.0f64; cols - 1];
    for i in 0..rows - 1 {
        for j in 0..cols - 1 {
            for a in 0..=PROBE {
                for b in 0..=PROBE {
                    let d = surf.at(i, a as f64 / PROBE as f64, j, b as f64 / PROBE as f64);
                    bend_u[i] = bend_u[i].max(len(d[3]));
                    bend_v[j] = bend_v[j].max(len(d[5]));
                }
            }
        }
    }
    let steps = |bend: f64, h: f64| -> usize {
        match tess.fn_ {
            Some(f) => (f / 4).max(2) as usize,
            // a chord of parameter length h / n leaves the curve by bend (h / n)^2 / 8
            None => ((bend * h * h / (8.0 * tess.fe)).sqrt().ceil() as usize).clamp(1, 4096),
        }
    };
    let nu: Vec<usize> = (0..rows - 1).map(|i| steps(bend_u[i], surf.ku[i + 1] - surf.ku[i])).collect();
    let nv: Vec<usize> = (0..cols - 1).map(|j| steps(bend_v[j], surf.kv[j + 1] - surf.kv[j])).collect();
    let (tu, tv): (usize, usize) = (nu.iter().sum(), nv.iter().sum());
    if (tu + 1).saturating_mul(tv + 1) > 2_000_000 {
        return Err(ShapeError::limit(format!(
            "patch needs {} x {} facets at this $fe; use a larger $fe or a smaller patch",
            tu, tv
        )));
    }
    // sample positions: (span, s)
    let positions = |n: &[usize]| -> Vec<(usize, f64)> {
        let mut out = Vec::new();
        for (k, steps) in n.iter().enumerate() {
            for a in 0..*steps {
                out.push((k, a as f64 / *steps as f64));
            }
        }
        out.push((n.len() - 1, 1.0));
        out
    };
    let (pu, pv) = (positions(&nu), positions(&nv));
    let cell = |i: usize, j: usize| format!("between rows {} and {}, columns {} and {}", i + 1, i + 2, j + 1, j + 2);
    // the hollow side must not be tighter than the thickness: test every
    // span at all its samples, ends included (curvature jumps at grid lines)
    let curvature_ok = |d: &[V3; 6], i: usize, j: usize| -> Result<V3> {
        let n = unit(cross(d[1], d[2])).ok_or_else(|| ShapeError::geometry(format!("patch: the grid folds or collapses {}", cell(i, j))))?;
        let (e, f, g) = (dot(d[1], d[1]), dot(d[1], d[2]), dot(d[2], d[2]));
        let (l, m, nn) = (dot(d[3], n), dot(d[4], n), dot(d[5], n));
        let det = e * g - f * f;
        // principal curvatures: roots of det k^2 - (e nn - 2 f m + g l) k + (l nn - m^2)
        let mean = (e * nn - 2.0 * f * m + g * l) / (2.0 * det);
        let gauss = (l * nn - m * m) / det;
        let root = (mean * mean - gauss).max(0.0).sqrt();
        for k in [mean - root, mean + root] {
            if !(1.0 - thickness * k > 1e-9) {
                return Err(ShapeError::limit(format!(
                    "patch thickness {} is more than the surface's radius of curvature ({}) {}: \
                     the far side would fold over itself; use a thinner patch, thicken the other side (negative thickness) or flatten the grid there",
                    fmt_num(thickness),
                    fmt_num((1000.0 / k.abs()).round() / 1000.0),
                    cell(i, j)
                )));
            }
        }
        Ok(n)
    };
    for i in 0..rows - 1 {
        for j in 0..cols - 1 {
            for a in 0..=nu[i] {
                for b in 0..=nv[j] {
                    curvature_ok(&surf.at(i, a as f64 / nu[i] as f64, j, b as f64 / nv[j] as f64), i, j)?;
                }
            }
        }
    }
    let mut near: Vec<V3> = Vec::with_capacity(pu.len() * pv.len());
    let mut far: Vec<V3> = Vec::with_capacity(pu.len() * pv.len());
    for &(i, su) in &pu {
        for &(j, sv) in &pv {
            let d = surf.at(i, su, j, sv);
            let n = curvature_ok(&d, i, j)?;
            // grid points exactly
            let p = if (su == 0.0 || su == 1.0) && (sv == 0.0 || sv == 1.0) { grid[i + su as usize][j + sv as usize] } else { d[0] };
            near.push(p);
            far.push(axpy(p, n, thickness));
        }
    }
    let w = pv.len();
    let at = |v: &Vec<V3>, a: usize, b: usize| v[a * w + b];
    let mut skin = Skin::default();
    for a in 0..pu.len() - 1 {
        for b in 0..w - 1 {
            let q = |v: &Vec<V3>| [at(v, a, b), at(v, a + 1, b), at(v, a + 1, b + 1), at(v, a, b + 1)];
            let (n, f) = (q(&near), q(&far));
            let d2 = |p: V3, q: V3| dot(sub(p, q), sub(p, q));
            let tris: [[usize; 3]; 2] = if d2(n[0], n[2]) <= d2(n[1], n[3]) { [[0, 1, 2], [0, 2, 3]] } else { [[0, 1, 3], [1, 2, 3]] };
            for t in tris {
                // no facet of the far face may be turned over
                let nn = cross(sub(n[t[1]], n[t[0]]), sub(n[t[2]], n[t[0]]));
                let nf = cross(sub(f[t[1]], f[t[0]]), sub(f[t[2]], f[t[0]]));
                if !(dot(nn, nf) > 0.0) {
                    let (i, j) = (pu[a].0, pv[b].0);
                    return Err(ShapeError::limit(format!(
                        "patch thickness {} folds the far side over itself {}; use a thinner patch or a smoother grid",
                        fmt_num(thickness),
                        cell(i, j)
                    )));
                }
                skin.tri(n[t[0]], n[t[1]], n[t[2]], true);
                skin.tri(f[t[0]], f[t[1]], f[t[2]], false);
            }
        }
    }
    // the rim, counter-clockwise seen from the normal side
    let mut rim: Vec<(usize, usize)> = Vec::new();
    rim.extend((0..pu.len() - 1).map(|a| (a, 0)));
    rim.extend((0..w - 1).map(|b| (pu.len() - 1, b)));
    rim.extend((1..pu.len()).rev().map(|a| (a, w - 1)));
    rim.extend((1..w).rev().map(|b| (0, b)));
    for k in 0..rim.len() {
        let (p, q) = (rim[k], rim[(k + 1) % rim.len()]);
        let (a, b, a2, b2) = (at(&near, p.0, p.1), at(&near, q.0, q.1), at(&far, p.0, p.1), at(&far, q.0, q.1));
        skin.tri(a, b, b2, false);
        skin.tri(a, b2, a2, false);
    }
    let mesh = skin.finish(src, "patch")?;
    refuse_crossing(mesh, "patch", "the grid curls back onto itself or the patch is too thick for it")
}
