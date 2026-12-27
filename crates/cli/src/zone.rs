//! The edge of the zones where a field is not judged, as a smooth line.
//!
//! The engine says yes or no at the nodes of its grid, and the field takes that to points about
//! a millimetre apart. Colouring triangles by it draws a saw. Here each point gets its distance
//! to the edge instead (positive: judged), smoothed along the surface, which a picture can cut
//! anywhere inside a triangle. The numbers themselves are not touched.

use reopenscad_geom::Mesh;
use std::collections::HashMap;

/// Points this many edges away from the zone's edge do not need a distance, when the points lie
/// as far apart as the nodes of the grid. More of them on a finer surface.
const RINGS: usize = 9;
/// Rounds of averaging: the edge moves by a fraction of a triangle, corners get a small radius.
const ROUNDS: usize = 24;

pub struct Zone {
    /// mm to the edge, positive where the value is judged. Far away only the sign means something.
    pub edge: Vec<f32>,
    /// The values; where there is none, one carried over from judged neighbours, so that a
    /// colour can be interpolated up to the edge. Never a number to show.
    pub filled: Vec<f32>,
}

/// Every point's neighbours, with the weights that make averaging blind to how the surface
/// happens to be cut into triangles (cotangents of the angles that face the edge).
fn neighbours(mesh: &Mesh) -> Vec<Vec<(u32, f64)>> {
    let mut near: Vec<Vec<(u32, f64)>> = vec![Vec::new(); mesh.verts.len()];
    for t in &mesh.tris {
        for k in 0..3 {
            let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            let from = |p: u32| [0, 1, 2].map(|i| mesh.verts[p as usize][i] - mesh.verts[c as usize][i]);
            let (u, v) = (from(a), from(b));
            let dot: f64 = (0..3).map(|i| u[i] * v[i]).sum();
            let cross = ((u[1] * v[2] - u[2] * v[1]).powi(2) + (u[2] * v[0] - u[0] * v[2]).powi(2) + (u[0] * v[1] - u[1] * v[0]).powi(2)).sqrt();
            let w = 0.5 * (dot / cross.max(1e-12)).clamp(-20.0, 20.0);
            for (a, b) in [(a, b), (b, a)] {
                match near[a as usize].iter_mut().find(|(j, _)| *j == b) {
                    Some((_, sum)) => *sum += w,
                    None => near[a as usize].push((b, w)),
                }
            }
        }
    }
    // a negative weight could overshoot
    near.iter_mut().flatten().for_each(|(_, w)| *w = w.max(1e-3));
    near
}

/// `None` when every value is judged. `grid` is the cell of the solver in mm: the yes or no comes
/// in steps of that size, so that is how far the averaging has to reach.
pub fn zone(mesh: &Mesh, values: &[f32], grid: f64) -> Option<Zone> {
    if values.iter().all(|v| v.is_finite()) {
        return None;
    }
    let near = neighbours(mesh);
    let sign = |i: usize| if values[i].is_finite() { 1.0 } else { -1.0 };
    let mut edge: Vec<f64> = vec![0.0; values.len()];

    // the edge passes half way between a judged point and its unjudged neighbour
    let mut middles: Vec<[f64; 3]> = Vec::new();
    let mut apart: Vec<f64> = Vec::new();
    let mut ring = vec![usize::MAX; values.len()];
    let mut band: Vec<usize> = Vec::new();
    for i in 0..values.len() {
        for j in near[i].iter().map(|(j, _)| *j as usize).filter(|j| sign(*j) != sign(i)) {
            if i < j {
                middles.push([0, 1, 2].map(|k| 0.5 * (mesh.verts[i][k] + mesh.verts[j][k])));
                apart.push((0..3).map(|k| (mesh.verts[i][k] - mesh.verts[j][k]).powi(2)).sum::<f64>().sqrt());
            }
            if ring[i] != 0 {
                ring[i] = 0;
                band.push(i);
            }
        }
    }
    apart.sort_by(f64::total_cmp);
    // points per cell; the reach of averaging grows with the root of its rounds
    let fine = apart.get(apart.len() / 2).map_or(1.0, |d| (grid / d.max(1e-9)).clamp(1.0, 4.0));
    let (rings, rounds) = ((RINGS as f64 * fine).ceil() as usize, (ROUNDS as f64 * fine * fine).ceil() as usize);
    let mut at = 0;
    while at < band.len() {
        let i = band[at];
        at += 1;
        if ring[i] < rings {
            for (j, _) in &near[i] {
                if ring[*j as usize] == usize::MAX {
                    ring[*j as usize] = ring[i] + 1;
                    band.push(*j as usize);
                }
            }
        }
    }
    halve(&mut middles, 0);
    for i in &band {
        edge[*i] = nearest(&middles, mesh.verts[*i], 0, f64::INFINITY).sqrt() * sign(*i);
    }
    // the rest carries on at the largest distance found: a jump in the numbers would draw a line
    let far = edge.iter().fold(1.0f64, |m, e| m.max(e.abs()));
    for i in (0..values.len()).filter(|i| ring[*i] == usize::MAX) {
        edge[i] = far * sign(i);
    }
    // the outermost ring keeps its distance and holds the rest in place
    let inner = band.partition_point(|i| ring[*i] < rings);
    // only the points of the band, side by side in memory: this loop is most of the work
    let mut place = vec![0u32; values.len()];
    band.iter().enumerate().for_each(|(at, i)| place[*i] = at as u32);
    let mut links: Vec<(u32, f64)> = Vec::new();
    let ends: Vec<(usize, f64)> = band[..inner].iter().map(|i| {
        links.extend(near[*i].iter().map(|(j, w)| (place[*j as usize], *w)));
        (links.len(), near[*i].iter().map(|(_, w)| w).sum())
    }).collect();
    let mut now: Vec<f64> = band.iter().map(|i| edge[*i]).collect();
    let mut next = now.clone();
    for _ in 0..rounds {
        let mut from = 0;
        for (((to, whole), was), e) in ends.iter().zip(&now).zip(&mut next) {
            *e = 0.5 * was + 0.5 * (links[from..*to].iter().map(|(j, w)| w * now[*j as usize]).sum::<f64>() / whole);
            from = *to;
        }
        std::mem::swap(&mut now, &mut next);
    }
    band.iter().zip(&now).for_each(|(i, e)| edge[*i] = *e);

    Some(Zone { edge: edge.iter().map(|e| *e as f32).collect(), filled: fill(&near, values) })
}

/// Orders points for `nearest`: the middle one along an axis in the middle, the smaller before it,
/// the larger behind it, and each side again along the next axis.
fn halve(points: &mut [[f64; 3]], axis: usize) {
    if points.len() > 1 {
        let (before, _, behind) = { let m = points.len() / 2; points.select_nth_unstable_by(m, |a, b| a[axis].total_cmp(&b[axis])) };
        halve(before, (axis + 1) % 3);
        halve(behind, (axis + 1) % 3);
    }
}

/// The square of the distance to the nearest of the points that `halve` ordered, or `best`.
fn nearest(points: &[[f64; 3]], p: [f64; 3], axis: usize, best: f64) -> f64 {
    if points.is_empty() {
        return best;
    }
    let (before, rest) = points.split_at(points.len() / 2);
    let (m, behind) = (rest[0], &rest[1..]);
    let best = best.min((0..3).map(|k| (m[k] - p[k]).powi(2)).sum::<f64>());
    let (first, other) = if p[axis] < m[axis] { (before, behind) } else { (behind, before) };
    let best = nearest(first, p, (axis + 1) % 3, best);
    if (m[axis] - p[axis]).powi(2) < best { nearest(other, p, (axis + 1) % 3, best) } else { best }
}

/// Values for the points without one, ring by ring from those that have one.
fn fill(near: &[Vec<(u32, f64)>], values: &[f32]) -> Vec<f32> {
    let mut out = values.to_vec();
    let mut open: Vec<usize> = (0..out.len()).filter(|i| !out[*i].is_finite()).collect();
    while !open.is_empty() {
        let found: Vec<(usize, f32)> = open
            .iter()
            .filter_map(|i| {
                let have: Vec<f32> = near[*i].iter().map(|(j, _)| out[*j as usize]).filter(|v| v.is_finite()).collect();
                (!have.is_empty()).then(|| (*i, have.iter().sum::<f32>() / have.len() as f32))
            })
            .collect();
        if found.is_empty() {
            break;
        }
        for (i, v) in found {
            out[i] = v;
        }
        open.retain(|i| !out[*i].is_finite());
    }
    for v in out.iter_mut().filter(|v| !v.is_finite()) {
        *v = 0.0;
    }
    out
}

/// The same surface with every triangle that crosses the edge cut along it, for a renderer
/// that colours whole triangles: the points of the unjudged side have the value NaN, and the
/// two sides share no point.
pub fn cut(mesh: &Mesh, values: &[f32], grid: f64) -> (Mesh, Vec<f32>) {
    let Some(z) = zone(mesh, values, grid) else { return (mesh.clone(), values.to_vec()) };
    let mut out = Mesh { verts: Vec::new(), tris: Vec::new(), src: Vec::new() };
    let mut colours: Vec<f32> = Vec::new();
    // points of the new surface: an old point, or the place where the edge crosses a side
    let mut known: HashMap<(u32, u32, bool), u32> = HashMap::new();
    let mut point = |a: u32, b: u32, judged: bool, out: &mut Mesh, colours: &mut Vec<f32>| -> u32 {
        let (a, b) = (a.min(b), a.max(b));
        *known.entry((a, b, judged)).or_insert_with(|| {
            let (i, j) = (a as usize, b as usize);
            let t = if a == b { 0.0 } else { (z.edge[i] / (z.edge[i] - z.edge[j])) as f64 };
            out.verts.push([0, 1, 2].map(|k| mesh.verts[i][k] + t * (mesh.verts[j][k] - mesh.verts[i][k])));
            colours.push(if judged { z.filled[i] + t as f32 * (z.filled[j] - z.filled[i]) } else { f32::NAN });
            out.verts.len() as u32 - 1
        })
    };
    for (n, t) in mesh.tris.iter().enumerate() {
        for judged in [true, false] {
            let on = |i: u32| (z.edge[i as usize] >= 0.0) == judged;
            let mut loop_: Vec<(u32, u32)> = Vec::with_capacity(4);
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                if on(a) {
                    loop_.push((a, a));
                }
                if on(a) != on(b) {
                    loop_.push((a, b));
                }
            }
            for k in 2..loop_.len() {
                let tri = [loop_[0], loop_[k - 1], loop_[k]].map(|(a, b)| point(a, b, judged, &mut out, &mut colours));
                out.tris.push(tri);
                out.src.push(mesh.src.get(n).copied().unwrap_or(0));
            }
        }
    }
    (out, colours)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat sheet of 1 mm triangles, judged where `on` says.
    fn sheet(on: impl Fn(f64, f64) -> bool) -> (Mesh, Vec<f32>) {
        let n = 40u32;
        let mut m = Mesh { verts: Vec::new(), tris: Vec::new(), src: Vec::new() };
        for y in 0..=n {
            for x in 0..=n {
                m.verts.push([x as f64, y as f64, 0.0]);
            }
        }
        for y in 0..n {
            for x in 0..n {
                let a = y * (n + 1) + x;
                m.tris.extend([[a, a + 1, a + n + 2], [a, a + n + 2, a + n + 1]]);
                m.src.extend([0, 0]);
            }
        }
        let v = m.verts.iter().map(|p| if on(p[0], p[1]) { p[0] as f32 } else { f32::NAN }).collect();
        (m, v)
    }

    #[test]
    fn a_slanted_edge_comes_out_straight() {
        // yes or no on a lattice makes steps of 1 mm along this line
        let line = |x: f64, y: f64| (x + 0.37 * y - 25.0) / (1.0f64 + 0.37 * 0.37).sqrt();
        let (m, v) = sheet(|x, y| line(x, y) < 0.0);
        let (c, w) = cut(&m, &v, 1.0);
        let mut worst = 0.0f64;
        let mut seen = 0;
        for (p, v) in c.verts.iter().zip(&w) {
            // points of the cut lie on no lattice line crossing
            let new = p[0].fract() != 0.0 || p[1].fract() != 0.0;
            if new && p[1] > 4.0 && p[1] < 36.0 && v.is_finite() {
                worst = worst.max(line(p[0], p[1]).abs());
                seen += 1;
            }
        }
        assert!(seen > 20 && worst < 0.25, "{seen} points, {worst} mm off the line");
        // nothing is lost and nothing is counted twice
        assert!((c.area() - m.area()).abs() < 1e-6 * m.area());
        for t in &c.tris {
            let nan = t.iter().filter(|i| w[**i as usize].is_nan()).count();
            assert!(nan == 0 || nan == 3, "a triangle is judged or it is not");
        }
    }

    #[test]
    fn steps_larger_than_the_triangles_are_smoothed_too() {
        // yes or no for blocks of 2 mm on points 1 mm apart, as on a small part
        let line = |x: f64, y: f64| (x + 0.37 * y - 25.0) / (1.0f64 + 0.37 * 0.37).sqrt();
        let block = |x: f64| 2.0 * (x / 2.0).floor() + 0.5;
        let (m, v) = sheet(|x, y| line(block(x), block(y)) < 0.0);
        let rough = |grid: f64| {
            let (c, w) = cut(&m, &v, grid);
            let off: Vec<f64> = c.verts.iter().zip(&w).filter(|(p, v)| (p[0].fract() != 0.0 || p[1].fract() != 0.0) && p[1] > 8.0 && p[1] < 32.0 && v.is_finite()).map(|(p, _)| line(p[0], p[1])).collect();
            off.iter().fold(f64::MIN, |a, b| a.max(*b)) - off.iter().fold(f64::MAX, |a, b| a.min(*b))
        };
        assert!(rough(2.0) < 0.5 * rough(1.0), "{} mm of steps left, {} mm before", rough(2.0), rough(1.0));
    }

    #[test]
    fn the_nearest_point_is_the_one_a_full_search_finds() {
        // scattered points, with many equal coordinates
        let at = |n: u64| [7919u64, 104729, 1299709].map(|k| ((n * k + n * n * 31) % 97 / 3) as f64 * 0.7);
        let mut points: Vec<[f64; 3]> = (1..400).map(at).collect();
        let all = points.clone();
        halve(&mut points, 0);
        for p in (400..900).map(|n| at(n).map(|x| x + 0.13)) {
            let full = all.iter().map(|m| (0..3).map(|k| (m[k] - p[k]).powi(2)).sum::<f64>()).fold(f64::INFINITY, f64::min);
            assert_eq!(nearest(&points, p, 0, f64::INFINITY), full);
        }
        assert_eq!(nearest(&[], [0.0; 3], 0, f64::INFINITY), f64::INFINITY);
    }

    #[test]
    fn values_reach_the_edge_and_a_judged_field_stays_as_it_is() {
        let (m, v) = sheet(|x, _| x < 20.5);
        let z = zone(&m, &v, 1.0).unwrap();
        assert!(z.filled.iter().all(|x| x.is_finite() && *x <= 20.0));
        assert!(v.iter().zip(&z.filled).all(|(a, b)| a.is_nan() || a == b), "judged values are not touched");
        let (m, v) = sheet(|_, _| true);
        assert!(zone(&m, &v, 1.0).is_none());
        let (_, v) = sheet(|_, _| false);
        assert!(zone(&m, &v, 1.0).unwrap().filled.iter().all(|x| *x == 0.0), "nothing judged: nothing invented");
    }
}
