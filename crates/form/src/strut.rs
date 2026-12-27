//! A bar along a smooth curve through points, with a thickness that may change along it. Round,
//! or a rib: `d` thick and `wide` across, with rounded edges. The ends are round.

use crate::{add, cross, dot, len, mul, square_to, sub, unit, V3};
use reopenscad_geom::Mesh;
use std::collections::HashMap;

pub struct Strut {
    pub points: Vec<V3>,
    /// Thickness at every point.
    pub d: Vec<f64>,
    /// Width across, at every point, for a rib.
    pub wide: Option<Vec<f64>>,
    /// Direction of the width. Left out: square to the plane of the points.
    pub across: Option<V3>,
    /// Radius of a rib's edges; left out: fully round.
    pub edge: Option<f64>,
}

const DIMS: usize = 5;

/// Slopes of the curve at its points: free for the position, without overshoot for the sizes.
fn slopes(p: &[[f64; DIMS]], h: &[f64]) -> Vec<[f64; DIMS]> {
    let n = p.len();
    let secant = |i: usize, k: usize| (p[i + 1][k] - p[i][k]) / h[i];
    let mut m = vec![[0.0; DIMS]; n];
    for k in 0..DIMS {
        let inner = |i: usize| (secant(i - 1, k) * h[i] + secant(i, k) * h[i - 1]) / (h[i - 1] + h[i]);
        for (i, slope) in m.iter_mut().enumerate() {
            slope[k] = match i {
                _ if n == 2 => secant(0, k),
                0 => 2.0 * secant(0, k) - inner(1),
                _ if i == n - 1 => 2.0 * secant(n - 2, k) - inner(n - 2),
                _ => inner(i),
            };
            if k >= 3 {
                let (a, b) = (secant(i.max(1) - 1, k), secant(i.min(n - 2), k));
                slope[k] = if a * b <= 0.0 { 0.0 } else { slope[k].abs().min(3.0 * a.abs().min(b.abs())) * a.signum() };
            }
        }
    }
    m
}

pub fn strut(s: &Strut, fe: f64, segments: Option<u32>, src: u32) -> Result<Mesh, String> {
    let n = s.points.len();
    if n < 2 {
        return Err("needs at least 2 points".into());
    }
    let wide = s.wide.clone().unwrap_or_else(|| s.d.clone());
    if let Some(i) = (0..n).find(|i| wide[*i] < s.d[*i] - 1e-9) {
        return Err(format!("at point {} it is {} thick and only {} wide; `wide` is the larger size", i + 1, s.d[i], wide[i]));
    }
    let p: Vec<[f64; DIMS]> = (0..n).map(|i| [s.points[i][0], s.points[i][1], s.points[i][2], s.d[i], wide[i]]).collect();
    let h: Vec<f64> = (0..n - 1).map(|i| len(sub(s.points[i + 1], s.points[i]))).collect();
    if let Some(i) = h.iter().position(|h| *h < 1e-9) {
        return Err(format!("points {} and {} are the same", i + 1, i + 2));
    }
    let m = slopes(&p, &h);
    let mut line: Vec<[f64; DIMS]> = Vec::new();
    for i in 0..n - 1 {
        let at = |t: f64| -> [f64; DIMS] {
            let (t2, t3) = (t * t, t * t * t);
            let c = [2.0 * t3 - 3.0 * t2 + 1.0, (t3 - 2.0 * t2 + t) * h[i], -2.0 * t3 + 3.0 * t2, (t3 - t2) * h[i]];
            std::array::from_fn(|k| c[0] * p[i][k] + c[1] * m[i][k] + c[2] * p[i + 1][k] + c[3] * m[i + 1][k])
        };
        let mut legs = 1usize;
        if let Some(f) = segments {
            legs = (f as usize).div_ceil(4).max(1);
        } else {
            loop {
                let mut off = 0.0f64;
                for k in 0..legs {
                    let (t0, t1) = (k as f64 / legs as f64, (k + 1) as f64 / legs as f64);
                    let (a, b) = (at(t0), at(t1));
                    for w in [0.25, 0.5, 0.75] {
                        let q = at(t0 + w * (t1 - t0));
                        let e: [f64; DIMS] = std::array::from_fn(|k| q[k] - (a[k] + w * (b[k] - a[k])));
                        off = off.max(len([e[0], e[1], e[2]])).max(e[3].abs() / 2.0).max(e[4].abs() / 2.0);
                    }
                }
                if off <= fe || legs > 4000 {
                    break;
                }
                legs = ((legs as f64 * (off / fe).sqrt()).ceil() as usize).max(legs + 1);
            }
        }
        line.extend((0..legs).map(|k| at(k as f64 / legs as f64)));
    }
    line.push(p[n - 1]);

    let pos = |i: usize| [line[i][0], line[i][1], line[i][2]];
    let last = line.len() - 1;
    let along: Vec<V3> = (0..=last)
        .map(|i| {
            let a = unit(sub(pos(i.max(1)), pos(i.max(1) - 1))).unwrap_or([0.0, 0.0, 1.0]);
            let b = unit(sub(pos(i.min(last - 1) + 1), pos(i.min(last - 1)))).unwrap_or(a);
            unit(add(a, b)).unwrap_or(a)
        })
        .collect();
    let rib = s.wide.is_some();
    let across = match s.across {
        Some(a) => Some(unit(a).ok_or("`across` is [0, 0, 0]")?),
        None if rib => {
            let mut sum = [0.0; 3];
            for i in 1..n - 1 {
                let c = cross(sub(s.points[i], s.points[0]), sub(s.points[i + 1], s.points[0]));
                sum = add(sum, if dot(c, sum) < 0.0 { mul(c, -1.0) } else { c });
            }
            let size = h.iter().sum::<f64>();
            Some(unit(sum).filter(|_| len(sum) > 1e-6 * size * size).ok_or("the points lie on a line, so say which way it is wide: `across=[0, 1, 0]`")?)
        }
        None => None,
    };
    let mut x = match across {
        Some(a) => a,
        None => square_to(along[0]),
    };
    let widest = line.iter().map(|l| l[3]).fold(0.0, f64::max);
    let quarter = match segments {
        Some(f) => (f as usize).div_ceil(4).max(1),
        None => ((std::f64::consts::FRAC_PI_4 / (1.0 - (fe / (widest / 2.0)).min(0.5)).acos()).ceil() as usize).clamp(2, 200),
    };
    // rounded rectangle, counter-clockwise: every ring has the same number of points
    let ring = |at: V3, t: V3, x: V3, d: f64, w: f64, r: f64| -> Vec<V3> {
        let y = cross(t, x);
        let mut out = Vec::with_capacity(4 * (quarter + 1));
        for (k, (sx, sy)) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)].into_iter().enumerate() {
            for j in 0..=quarter {
                // exact at the quarters, so that points that should meet do
                let (s, c) = if j == 0 { (0.0, 1.0) } else if j == quarter { (1.0, 0.0) } else { (std::f64::consts::FRAC_PI_2 * j as f64 / quarter as f64).sin_cos() };
                let (cx, cy) = match k {
                    0 => (c, s),
                    1 => (-s, c),
                    2 => (-c, -s),
                    _ => (s, -c),
                };
                let (u, v) = (sx * (w / 2.0 - r).max(0.0) + r * cx, sy * (d / 2.0 - r).max(0.0) + r * cy);
                out.push(add(at, add(mul(x, u), mul(y, v))));
            }
        }
        out
    };
    let mut rings: Vec<Vec<V3>> = Vec::new();
    for i in 0..=last {
        let t = along[i];
        let flat = sub(if across.is_some() { across.unwrap() } else { x }, mul(t, dot(if across.is_some() { across.unwrap() } else { x }, t)));
        if len(flat) < 0.05 {
            return Err(format!("near {} it runs along `across`, so its width has no direction there", at_text(pos(i))));
        }
        x = unit(flat).unwrap();
        let (d, w) = (line[i][3], line[i][4]);
        let r = s.edge.filter(|_| rib).unwrap_or(d / 2.0).min(d / 2.0);
        let cap = |sign: f64, k: usize| {
            let (s, c) = if k == quarter { (1.0, 0.0) } else { (std::f64::consts::FRAC_PI_2 * k as f64 / quarter as f64).sin_cos() };
            ring(add(pos(i), mul(t, sign * d / 2.0 * s)), t, x, d * c, w - 2.0 * r * (1.0 - c), r * c)
        };
        if i == 0 {
            rings.extend((1..=quarter).rev().map(|k| cap(-1.0, k)));
        }
        rings.push(ring(pos(i), t, x, d, w, r));
        if i == last {
            rings.extend((1..=quarter).map(|k| cap(1.0, k)));
        }
    }
    let mut mesh = Mesh { verts: Vec::new(), tris: Vec::new(), src: Vec::new() };
    let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
    let numbered: Vec<Vec<u32>> = rings
        .iter()
        .map(|r| {
            r.iter()
                .map(|p| {
                    *ids.entry(p.map(|x| (x * 1e7).round() as i64)).or_insert_with(|| {
                        mesh.verts.push(*p);
                        mesh.verts.len() as u32 - 1
                    })
                })
                .collect()
        })
        .collect();
    for w in numbered.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        for i in 0..a.len() {
            let j = (i + 1) % a.len();
            let mut tri = |t: [u32; 3]| {
                if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                    mesh.tris.push(t);
                }
            };
            tri([a[i], a[j], b[j]]);
            tri([a[i], b[j], b[i]]);
        }
    }
    mesh.src = vec![src; mesh.tris.len()];
    mesh.validate().map_err(|e| format!("it does not close into a solid ({e}): a bend is too tight for its thickness, or two points are too close"))?;
    Ok(mesh)
}

fn at_text(p: V3) -> String {
    format!("[{:.1}, {:.1}, {:.1}]", p[0], p[1], p[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(points: Vec<V3>, d: Vec<f64>) -> Strut {
        Strut { points, d, wide: None, across: None, edge: None }
    }

    #[test]
    fn a_straight_strut_is_a_capsule() {
        let m = strut(&plain(vec![[0.0; 3], [0.0, 0.0, 30.0]], vec![10.0; 2]), 0.005, None, 1).unwrap();
        let want = std::f64::consts::PI * 25.0 * 30.0 + 4.0 / 3.0 * std::f64::consts::PI * 125.0;
        assert!((m.volume() - want).abs() < 0.01 * want, "{} {want}", m.volume());
        let (lo, hi) = m.bounds().unwrap();
        assert!((lo[2] + 5.0).abs() < 1e-9 && (hi[2] - 35.0).abs() < 1e-9);
    }

    #[test]
    fn a_rib_has_its_width_and_flat_sides() {
        let mut s = plain(vec![[0.0; 3], [20.0, 0.0, 8.0], [40.0, 0.0, 0.0]], vec![4.0, 3.0, 5.0]);
        s.wide = Some(vec![20.0; 3]);
        for edge in [None, Some(0.0), Some(1.0)] {
            s.edge = edge;
            let m = strut(&s, 0.02, None, 1).unwrap();
            let (lo, hi) = m.bounds().unwrap();
            assert!((hi[1] - 10.0).abs() < 1e-9 && (lo[1] + 10.0).abs() < 1e-9, "{edge:?} {lo:?} {hi:?}");
        }
        s.points = vec![[0.0; 3], [20.0, 0.0, 0.0], [40.0, 0.0, 0.0]];
        assert!(strut(&s, 0.02, None, 1).unwrap_err().contains("across="));
    }

    #[test]
    fn sizes_do_not_overshoot() {
        let m = strut(&plain(vec![[0.0; 3], [10.0, 0.0, 0.0], [20.0, 0.0, 0.0], [30.0, 0.0, 0.0]], vec![4.0, 4.0, 8.0, 8.0]), 0.02, None, 1).unwrap();
        let (lo, hi) = m.bounds().unwrap();
        assert!(hi[2] <= 4.0 + 1e-9 && lo[2] >= -4.0 - 1e-9);
    }
}
