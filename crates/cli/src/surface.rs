//! Small geometry questions the structural checks ask of a mesh: which part of its surface a
//! `loads()` statement selects, points to keep movements at, and what a printed part weighs.

use crate::structure_host::{Place, V3};
use reopenscad_analysis::MeshIndex;
use reopenscad_geom::Mesh;
use reopenscad_lang::PrintSettings;
use std::collections::{HashMap, HashSet};

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mix(a: V3, b: V3, t: f64) -> V3 {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn length(a: V3) -> f64 {
    dot(a, a).sqrt()
}
pub fn distance(a: V3, b: V3) -> f64 {
    length(sub(a, b))
}

fn area_of(t: &[V3; 3]) -> f64 {
    0.5 * length(cross(sub(t[1], t[0]), sub(t[2], t[0])))
}
fn centre_of(t: &[V3; 3]) -> V3 {
    [0, 1, 2].map(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0)
}

/// Halves a triangle across its longest edge until every edge is at most `step`. A piece that
/// `keep(centre, radius)` refuses is dropped with everything in it.
fn split(t: [V3; 3], step: f64, keep: &dyn Fn(V3, f64) -> bool, out: &mut dyn FnMut(&[V3; 3])) {
    let mut stack = vec![t];
    while let Some(t) = stack.pop() {
        let c = centre_of(&t);
        let radius = t.iter().map(|p| distance(*p, c)).fold(0.0, f64::max);
        if !keep(c, radius) {
            continue;
        }
        let edges = [distance(t[0], t[1]), distance(t[1], t[2]), distance(t[2], t[0])];
        let k = (0..3).max_by(|a, b| edges[*a].total_cmp(&edges[*b])).unwrap_or(0);
        if edges[k] <= step {
            out(&t);
            continue;
        }
        let (a, b, far) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
        let m = mix(a, b, 0.5);
        stack.push([m, b, far]);
        stack.push([a, m, far]);
    }
}

/// The corners of what a box leaves of a triangle.
fn clip(t: &[V3; 3], lo: V3, hi: V3) -> Vec<V3> {
    let mut poly = t.to_vec();
    for k in 0..3 {
        for (limit, sign) in [(lo[k], 1.0), (hi[k], -1.0)] {
            let inside = |p: &V3| (p[k] - limit) * sign >= 0.0;
            let mut next = Vec::with_capacity(poly.len() + 2);
            for i in 0..poly.len() {
                let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                if inside(&a) {
                    next.push(a);
                }
                if inside(&a) != inside(&b) {
                    next.push(mix(a, b, (limit - a[k]) / (b[k] - a[k])));
                }
            }
            poly = next;
            if poly.is_empty() {
                return poly;
            }
        }
    }
    poly
}

/// Corners of the surface inside a box.
pub fn corners_in(mesh: &Mesh, lo: V3, hi: V3) -> Vec<V3> {
    let (lo, hi) = (lo.map(|x| x - 1e-6), hi.map(|x| x + 1e-6));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for i in 0..mesh.tris.len() {
        for p in clip(&mesh.tri(i), lo, hi) {
            if seen.insert(p.map(|x| x.to_bits())) {
                out.push(p);
            }
        }
    }
    out
}

/// Why a place selects no surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Miss {
    Nothing,
    /// The box meets the surface in a line or a point.
    Line,
    /// This one of the points has no surface near it.
    Point(usize),
}

/// Area and centre of the surface a place selects.
pub fn select(mesh: &Mesh, place: &Place) -> Result<(f64, V3), Miss> {
    // area, and area times centre
    let sum = std::cell::Cell::new([0.0f64; 4]);
    let add = |t: &[V3; 3]| {
        let (a, c, mut s) = (area_of(t), centre_of(t), sum.get());
        s[3] += a;
        for k in 0..3 {
            s[k] += a * c[k];
        }
        sum.set(s);
    };
    match place {
        Place::Box { lo, hi } => {
            let taken = |slack: f64, add: &dyn Fn(&[V3; 3])| {
                let (lo, hi) = (lo.map(|x| x - slack), hi.map(|x| x + slack));
                for i in 0..mesh.tris.len() {
                    let p = clip(&mesh.tri(i), lo, hi);
                    for k in 2..p.len() {
                        add(&[p[0], p[k - 1], p[k]]);
                    }
                }
            };
            // a face in the plane of a flat box is found by making the box a hair thicker.
            // A line is found too then, as a strip: it grows with the thickness, a face stays
            const HAIR: f64 = 1e-6;
            taken(HAIR, &add);
            let thicker = std::cell::Cell::new(0.0);
            taken(3.0 * HAIR, &|t| thicker.set(thicker.get() + area_of(t)));
            let area = sum.get()[3];
            if area > 0.0 && area - 0.5 * (thicker.get() - area) < 0.01 * area {
                return Err(Miss::Line);
            }
        }
        Place::On(other) => {
            const TOUCH: f64 = 0.05;
            let index = MeshIndex::new(other);
            let size = mesh.bounds().map_or(1.0, |(lo, hi)| distance(lo, hi));
            let near = |c: V3, r: f64| index.nearest_within(c, TOUCH + r).is_some();
            // a small contact needs small pieces to be seen
            for step in [(size / 100.0).max(0.2), (size / 1000.0).max(0.05)] {
                for i in 0..mesh.tris.len() {
                    split(mesh.tri(i), step, &near, &mut |t| {
                        if index.nearest_within(centre_of(t), TOUCH).is_some() {
                            add(t);
                        }
                    });
                }
                if sum.get()[3] > 0.0 {
                    break;
                }
            }
        }
        Place::Near { points, r } => {
            let near = |c: V3, reach: f64| points.iter().any(|p| distance(*p, c) <= r + reach);
            let hit = std::cell::RefCell::new(vec![false; points.len()]);
            for step in [r / 6.0, r / 60.0] {
                sum.set([0.0; 4]);
                for i in 0..mesh.tris.len() {
                    split(mesh.tri(i), step, &near, &mut |t| {
                        let c = centre_of(t);
                        let mut any = false;
                        for (k, p) in points.iter().enumerate() {
                            if distance(*p, c) <= *r {
                                hit.borrow_mut()[k] = true;
                                any = true;
                            }
                        }
                        if any {
                            add(t);
                        }
                    });
                }
                if hit.borrow().iter().all(|h| *h) {
                    break;
                }
            }
            let missed = hit.borrow().iter().position(|h| !h);
            if let Some(k) = missed {
                return Err(Miss::Point(k));
            }
        }
    }
    let [x, y, z, area] = sum.get();
    if area > 1e-9 {
        Ok((area, [x / area, y / area, z / area]))
    } else {
        Err(Miss::Nothing)
    }
}

/// Is there a face looking along `out` under a screw head? Tried at 24 places of the ring.
pub fn seat_found(index: &MeshIndex, at: V3, out: V3, head: f64, d: f64) -> bool {
    let out = unit(out);
    let side = if out[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let u = unit(cross(out, side));
    let v = cross(out, u);
    let r = (head + d) / 4.0;
    let hits = (0..24)
        .filter(|k| {
            let (s, c) = (*k as f64 * std::f64::consts::TAU / 24.0).sin_cos();
            let p = [0, 1, 2].map(|i| at[i] + r * (c * u[i] + s * v[i]));
            index.nearest_within(p, 0.25 * head).map_or(false, |n| dot(index.normal(n.tri), out) > 0.5)
        })
        .count();
    hits > 0
}

pub fn unit(a: V3) -> V3 {
    let n = length(a);
    if n > 0.0 {
        a.map(|x| x / n)
    } else {
        a
    }
}

/// The same surface in smaller triangles: every edge longer than a step is halved until none
/// is, which adds about `count` points. Neighbours split a shared edge alike, so the surface
/// stays closed. The same mesh always gives the same points; the first ones are its own.
pub fn skin(mesh: &Mesh, count: usize) -> Mesh {
    let step = (2.0 * mesh.area() / count as f64).sqrt().max(1e-6);
    let mut verts = mesh.verts.clone();
    let mut halves: HashMap<(u32, u32), u32> = HashMap::new();
    let (mut tris, mut src) = (Vec::with_capacity(mesh.tris.len()), Vec::with_capacity(mesh.tris.len()));
    for (i, t) in mesh.tris.iter().enumerate() {
        let mut stack = vec![*t];
        while let Some(t) = stack.pop() {
            let edge = |k: usize| (t[k], t[(k + 1) % 3]);
            let long = |k: &usize| distance(verts[edge(*k).0 as usize], verts[edge(*k).1 as usize]);
            let k = (0..3).max_by(|a, b| long(a).total_cmp(&long(b))).unwrap_or(0);
            if long(&k) <= step {
                tris.push(t);
                src.push(mesh.src.get(i).copied().unwrap_or(0));
                continue;
            }
            let ((a, b), far) = (edge(k), t[(k + 2) % 3]);
            let m = *halves.entry((a.min(b), a.max(b))).or_insert_with(|| {
                verts.push(mix(verts[a.min(b) as usize], verts[a.max(b) as usize], 0.5));
                verts.len() as u32 - 1
            });
            stack.push([m, b, far]);
            stack.push([a, m, far]);
        }
    }
    Mesh { verts, tris, src }
}

/// The shares of a triangle's corners in a point of it: they add up to 1.
pub fn shares(t: &[V3; 3], p: V3) -> V3 {
    let (e, f, q) = (sub(t[1], t[0]), sub(t[2], t[0]), sub(p, t[0]));
    let (ee, ef, ff, qe, qf) = (dot(e, e), dot(e, f), dot(f, f), dot(q, e), dot(q, f));
    let whole = ee * ff - ef * ef;
    if !(whole > 1e-12 * ee * ff) {
        // a sliver: its nearest corner
        let k = (0..3).min_by(|a, b| distance(t[*a], p).total_cmp(&distance(t[*b], p))).unwrap_or(0);
        return [0, 1, 2].map(|i| if i == k { 1.0 } else { 0.0 });
    }
    let (v, w) = (((ff * qe - ef * qf) / whole).clamp(0.0, 1.0), ((ee * qf - ef * qe) / whole).clamp(0.0, 1.0));
    [(1.0 - v - w).max(0.0), v, w]
}

/// About `count` places spread evenly over the surface inside a box, each standing for the
/// same area.
pub fn samples_in(mesh: &Mesh, lo: V3, hi: V3, count: usize) -> Vec<V3> {
    let (lo, hi) = (lo.map(|x| x - 1e-6), hi.map(|x| x + 1e-6));
    let mut pieces: Vec<[V3; 3]> = Vec::new();
    for i in 0..mesh.tris.len() {
        let p = clip(&mesh.tri(i), lo, hi);
        pieces.extend((2..p.len()).map(|k| [p[0], p[k - 1], p[k]]));
    }
    let whole: f64 = pieces.iter().map(area_of).sum();
    if !(whole > 1e-9) {
        return Vec::new();
    }
    // one place each time another share of the area has gone by
    let share = whole / count as f64;
    let (mut out, mut gone, mut next) = (Vec::with_capacity(count), 0.0, 0.5 * share);
    for t in &pieces {
        split(*t, (2.0 * share).sqrt(), &|_, _| true, &mut |t| {
            gone += area_of(t);
            if gone >= next {
                out.push(centre_of(t));
                next += share * ((gone - next) / share + 1.0).floor();
            }
        });
    }
    out
}

/// The turn, as a vector in radians, of the rigid motion that fits the movements best.
/// `None` when the places lie on one line.
pub fn turn(points: &[V3], moves: &[V3]) -> Option<V3> {
    let n = points.len().max(1) as f64;
    let mean = |v: &[V3]| [0, 1, 2].map(|k| v.iter().map(|p| p[k]).sum::<f64>() / n);
    let (centre, level) = (mean(points), mean(moves));
    let mut a = [[0.0; 3]; 3];
    let mut b = [0.0; 3];
    for (p, u) in points.iter().zip(moves) {
        let x = sub(*p, centre);
        let xx = dot(x, x);
        let m = cross(x, sub(*u, level));
        for r in 0..3 {
            b[r] += m[r];
            for c in 0..3 {
                a[r][c] += if r == c { xx } else { 0.0 } - x[r] * x[c];
            }
        }
    }
    let det = |m: &[[f64; 3]; 3]| dot(m[0], cross(m[1], m[2]));
    let whole = det(&a);
    let size = a[0][0] + a[1][1] + a[2][2];
    if !(whole > 1e-6 * size.powi(3)) {
        return None;
    }
    Some([0, 1, 2].map(|k| {
        let mut m = a;
        (0..3).for_each(|r| m[r][k] = b[r]);
        det(&m) / whole
    }))
}

/// Share of solid plastic in a printed part: 1 in the shell, the infill inside. `mesh` is in
/// print pose. Walls count to side faces, solid layers to faces that look up or down.
pub fn solid_share(mesh: &Mesh, p: &PrintSettings) -> f64 {
    let fill = (p.infill / 100.0).clamp(0.0, 1.0);
    let volume = mesh.volume();
    if fill >= 1.0 || volume <= 0.0 {
        return 1.0;
    }
    let layers = |n: Option<u32>| p.layer * n.map_or((0.8 / p.layer - 1e-9).ceil(), |n| n as f64);
    let thick = [p.walls as f64 * p.line, layers(p.top), layers(p.bottom)];
    let mut faces: [Vec<[u32; 3]>; 3] = Default::default();
    for (i, t) in mesh.tris.iter().enumerate() {
        let q = mesh.tri(i);
        let n = unit(cross(sub(q[1], q[0]), sub(q[2], q[0])));
        faces[if n[2] > 0.7071 { 1 } else if n[2] < -0.7071 { 2 } else { 0 }].push(*t);
    }
    let shells: Vec<Option<MeshIndex>> = faces.into_iter().map(|f| (!f.is_empty()).then(|| MeshIndex::from_owned(mesh.verts.clone(), f.clone(), vec![0; f.len()]))).collect();
    let whole = MeshIndex::new(mesh);
    let Some((lo, hi)) = mesh.bounds() else { return 1.0 };
    let h = (volume / 60_000.0).cbrt();
    let lines = [0, 1].iter().map(|k| ((hi[*k] - lo[*k]) / h).ceil().clamp(8.0, 400.0) as usize).product::<usize>();
    const BATCH: usize = 64;
    let rows: Vec<usize> = (0..lines.div_ceil(BATCH)).collect();
    // one line up through the part per place; what lies inside is sampled along it. The
    // places fill the plane evenly without lying in rows, which a thin shell could fall between
    let row = |j: &usize| -> (f64, f64) {
        let (mut inside, mut solid) = (0.0, 0.0);
        for i in j * BATCH..(j + 1) * BATCH {
            let part = |step: f64| (0.5 + (i + 1) as f64 * step).fract();
            let (x, y) = (lo[0] + (hi[0] - lo[0]) * part(0.819_172_513_396_164_4), lo[1] + (hi[1] - lo[1]) * part(0.671_043_606_703_789_3));
            let hits = whole.ray([x, y, lo[2] - 1.0], [0.0, 0.0, 1.0], hi[2] - lo[2] + 2.0);
            let (mut depth, mut from) = (0i32, 0.0);
            for hit in &hits {
                let z = hit.point[2];
                if hit.entering {
                    if depth == 0 {
                        from = z;
                    }
                    depth += 1;
                } else {
                    depth -= 1;
                    if depth == 0 && z > from {
                        let steps = ((z - from) / h).ceil().max(4.0) as usize;
                        let dz = (z - from) / steps as f64;
                        for k in 0..steps {
                            let q = [x, y, from + dz * (k as f64 + part(0.549_700_477_901_970_3))];
                            let shell = (0..3).any(|c| thick[c] > 0.0 && shells[c].as_ref().map_or(false, |s| s.nearest_within(q, thick[c]).is_some()));
                            inside += dz;
                            solid += dz * if shell { 1.0 } else { fill };
                        }
                    }
                }
            }
        }
        (inside, solid)
    };
    let sums = crate::build::Pool::with_default_threads().map(&rows, row);
    let (inside, solid) = sums.iter().fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
    if inside > 0.0 {
        solid / inside
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(lo: V3, hi: V3) -> Mesh {
        let v = |i: usize| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let tris: Vec<[u32; 3]> = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
        Mesh { verts: (0..8).map(v).collect(), src: vec![0; tris.len()], tris }
    }

    #[test]
    fn places_select_the_surface_they_name() {
        let m = cube([0.0; 3], [100.0, 20.0, 10.0]);
        assert!((m.volume() - 20000.0).abs() < 1e-6);
        let (a, c) = select(&m, &Place::Box { lo: [90.0, 0.0, 10.0], hi: [100.0, 20.0, 10.0] }).unwrap();
        assert!((a - 200.0).abs() < 1e-2 && distance(c, [95.0, 10.0, 10.0]) < 1e-2, "{a} {c:?}");
        assert!(select(&m, &Place::Box { lo: [40.0, 5.0, 3.0], hi: [50.0, 10.0, 6.0] }) == Err(Miss::Nothing), "inside the solid there is no surface");
        let wall = std::sync::Arc::new(cube([-10.0, -40.0, -40.0], [0.0, 40.0, 40.0]));
        let (a, c) = select(&m, &Place::On(wall)).unwrap();
        assert!((a - 200.0).abs() < 1.0 && c[0].abs() < 1e-9, "{a} {c:?}");
        let (a, _) = select(&m, &Place::Near { points: vec![[50.0, 10.0, 10.0]], r: 4.0 }).unwrap();
        assert!((a - 16.0 * std::f64::consts::PI).abs() < 2.0, "{a}");
        assert_eq!(select(&m, &Place::Near { points: vec![[50.0, 10.0, 10.0], [50.0, 10.0, 30.0]], r: 4.0 }), Err(Miss::Point(1)));
        assert_eq!(select(&m, &Place::Box { lo: [60.0, -1.0, -1.0], hi: [60.0, 21.0, 11.0] }), Err(Miss::Line));
        let index = MeshIndex::new(&m);
        assert!(seat_found(&index, [50.0, 10.0, 10.0], [0.0, 0.0, 1.0], 8.0, 4.0));
        assert!(!seat_found(&index, [50.0, 10.0, 10.0], [0.0, 0.0, -1.0], 8.0, 4.0), "the frame points into the part");
        assert!(!seat_found(&index, [50.0, 10.0, 40.0], [0.0, 0.0, 1.0], 8.0, 4.0));
    }

    #[test]
    fn numbers_between_the_points_follow_a_tilt() {
        let m = cube([0.0; 3], [100.0, 20.0, 10.0]);
        let s = skin(&m, 3000);
        assert!(s.validate().is_ok() && s.verts[..8] == m.verts[..], "still closed, its own corners first");
        assert!((s.area() - m.area()).abs() < 1e-6 && (s.volume() - m.volume()).abs() < 1e-6);
        let index = MeshIndex::new(&s);
        let f = |p: V3| 0.01 * p[2] - 0.02 * p[0];
        for p in [[33.3, 7.7, 10.0], [99.0, 20.0, 5.0], [100.0, 20.0, 10.0]] {
            let t = index.tri(index.nearest(p).unwrap().tri);
            let w = shares(&t, p);
            assert!((w[0] + w[1] + w[2] - 1.0).abs() < 1e-12 && ((0..3).map(|k| w[k] * f(t[k])).sum::<f64>() - f(p)).abs() < 1e-9, "{p:?}: {w:?}");
        }
    }

    #[test]
    fn a_turn_is_read_from_the_movement_of_a_face() {
        let m = cube([0.0; 3], [100.0, 20.0, 10.0]);
        let at = samples_in(&m, [100.0, 0.0, 0.0], [100.0, 20.0, 10.0], 300);
        assert!(at.len() > 250 && at.len() < 350 && at.iter().all(|p| p[0] == 100.0), "{}", at.len());
        let mean = at.iter().map(|p| p[1]).sum::<f64>() / at.len() as f64;
        assert!((mean - 10.0).abs() < 0.3, "evenly spread: {mean}");
        let w = [0.001, -0.02, 0.003];
        let moves: Vec<V3> = at.iter().map(|p| { let t = cross(w, *p); [t[0] + 5.0, t[1], t[2] - 1.0] }).collect();
        assert!(distance(turn(&at, &moves).unwrap(), w) < 1e-9);
        let line = [[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]];
        assert_eq!(turn(&line, &line), None);
        assert!(samples_in(&m, [0.0, 0.0, 11.0], [100.0, 20.0, 12.0], 10).is_empty());
    }

    #[test]
    fn the_shell_of_a_block_is_solid_and_the_rest_is_infill() {
        let m = cube([0.0; 3], [40.0, 30.0, 20.0]);
        let p = PrintSettings { infill: 20.0, walls: 3, layer: 0.2, line: 0.42, top: None, bottom: None, pattern: "gyroid".into() };
        let core = (40.0 - 2.52) * (30.0 - 2.52) * (20.0 - 1.6) / 24000.0;
        let want = 1.0 - core * 0.8;
        let got = solid_share(&m, &p);
        assert!((got - want).abs() < 0.01, "{got} against {want}");
        assert_eq!(solid_share(&m, &PrintSettings { infill: 100.0, ..p }), 1.0);
    }
}
