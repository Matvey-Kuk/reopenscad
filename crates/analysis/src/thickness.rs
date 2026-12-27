//! `thickness`: the thinnest wall of a solid, and the thinnest stroke of a 2D shape.

use crate::index::{Aabb, MeshIndex, Tree};
use crate::v::*;
use crate::Unknown;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThicknessOptions {
    /// Largest distance in mm from any surface point to a sample. `None` picks 0.5 mm, or
    /// coarser for parts with more than 1500 cm2 of surface so that about two million samples
    /// are taken.
    pub spacing: Option<f64>,
    /// Two faces form a wall when they face each other within this many degrees of exactly
    /// opposite. Faces meeting at a sharper angle than that form an edge, not a wall.
    pub max_taper_deg: f64,
    /// Worker threads; 0 picks the machine's parallelism.
    pub threads: usize,
}

impl Default for ThicknessOptions {
    fn default() -> Self {
        ThicknessOptions { spacing: None, max_taper_deg: 30.0, threads: 0 }
    }
}

/// Result of [`thickness`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thickness {
    /// Thinnest wall found, mm.
    pub thickness: f64,
    /// The sample on the surface where it was found, and the point opposite it.
    pub at: V3,
    pub opposite: V3,
    pub tri: u32,
    pub opposite_tri: u32,
    pub src: u32,
    pub opposite_src: u32,
    /// The spacing actually used, mm: no surface point is farther than this from a sample.
    pub spacing: f64,
    /// Samples taken, and how many of them faced an opposing wall.
    pub samples: usize,
    pub wall_samples: usize,
    pub max_taper_deg: f64,
    /// A triangle narrower than this, in mm, is three points on a line up to rounding (1e-13 of
    /// the part's diagonal): it is not sampled and rays pass through it. No distance is too
    /// small to be a wall.
    pub floor: f64,
    /// Triangles left out because they are narrower than `floor`.
    pub slivers: usize,
}

/// Height of a triangle over its longest edge: 0 for three points on a line.
fn height(t: &[V3; 3]) -> f64 {
    let l = dist(t[0], t[1]).max(dist(t[1], t[2])).max(dist(t[2], t[0]));
    if l > 0.0 {
        norm(tri_normal(t)) / l
    } else {
        0.0
    }
}

/// Midpoints of the pieces a triangle is cut into until every piece's longest edge is at most
/// `1.5 * spacing` (so no point is farther than `spacing` from a sample).
fn samples(t: &[V3; 3], spacing: f64, out: &mut Vec<V3>) {
    let limit2 = (1.5 * spacing) * (1.5 * spacing);
    let mut stack: Vec<([V3; 3], u32)> = vec![(*t, 0)];
    while let Some((t, depth)) = stack.pop() {
        let l = [dot(sub(t[1], t[0]), sub(t[1], t[0])), dot(sub(t[2], t[1]), sub(t[2], t[1])), dot(sub(t[0], t[2]), sub(t[0], t[2]))];
        let k = if l[0] >= l[1] && l[0] >= l[2] {
            0
        } else if l[1] >= l[2] {
            1
        } else {
            2
        };
        if l[k] <= limit2 || depth >= 24 {
            out.push(scale(add(add(t[0], t[1]), t[2]), 1.0 / 3.0));
            continue;
        }
        let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
        let m = mid(a, b);
        stack.push(([a, m, c], depth + 1));
        stack.push(([m, b, c], depth + 1));
    }
}

/// Thinnest wall of a solid.
///
/// Method: the surface is sampled so that no point is farther than `spacing` from a sample
/// (every triangle gets at least one). From each sample a ray goes straight into the material
/// along the inward normal; the distance to the face where it leaves the material is the local
/// thickness. A sample counts only when that far face looks back at it: the two faces must be
/// opposed within `max_taper_deg` (30 degrees by default). Faces that meet at a sharper angle,
/// such as the two sides of a wedge or a chamfer and its neighbour, form an edge and are left
/// out, so a sharp edge never reports a thickness near zero.
///
/// No wall is too thin: the ray starts on the surface and sees every triangle but the sample's
/// own, so a floor of 1e-5 mm is measured as 1e-5 mm, never skipped in favour of the next wall.
///
/// Slivers: a triangle that is, up to the rounding of its coordinates (1e-13 of the part's
/// diagonal), three points on a line has no direction of its own. It is not sampled and a ray
/// passes through it.
///
/// Sampling is adaptive and gives what sampling everything at `spacing` gives. Every triangle
/// is sampled once first; the thinnest wall seen is a bound. Then each triangle is cut into
/// pieces: a piece whose own sample cannot get under the bound anywhere on the piece against
/// the face it met (the wall thins by the tangent of the angle between the two faces per mm,
/// not at all between parallel faces) is left whole, and so is a piece with no face looking
/// back at it within the bound behind it; the others are cut down to `spacing`.
/// Any other face behind the piece has triangles of its own and is sampled from its side.
///
/// Accuracy: each sample's distance is exact on the facets up to rounding. The minimum is over
/// samples, so a thin spot smaller than `spacing` that has no triangle of its own can be missed;
/// a tapering wall is reported at its thinnest sample, not at its very tip.
pub fn thickness(part: &MeshIndex, opts: &ThicknessOptions) -> Result<Thickness, Unknown> {
    if part.is_empty() {
        return Err(Unknown::Empty("part"));
    }
    let n = part.len();
    let mut area = 0.0;
    for i in 0..n {
        area += 0.5 * norm(tri_normal(&part.tri(i as u32)));
    }
    let spacing = match opts.spacing {
        Some(s) if s > 0.0 && s.is_finite() => s,
        Some(_) => return Err(Unknown::Unsupported("spacing must be positive".into())),
        None => {
            // 0.5 mm, or coarser until about two million samples are left. Long thin triangles
            // take many more samples than their area suggests, so the samples are counted.
            let mut s = 0.5f64.max((area / 6.0e5).sqrt());
            let mut pts: Vec<V3> = Vec::new();
            for _ in 0..4 {
                let mut count = 0usize;
                for i in 0..n {
                    pts.clear();
                    samples(&part.tri(i as u32), s, &mut pts);
                    count += pts.len();
                }
                if count <= 2_500_000 {
                    break;
                }
                s *= (count as f64 / 2.0e6).sqrt();
            }
            s
        }
    };
    let cos_min = opts.max_taper_deg.to_radians().cos();
    // Rounding scale of the coordinates: a triangle narrower than this is three points on a
    // line and has no direction of its own.
    let floor = part.bounds().map_or(0.0, |b| 1e-13 * dist(b.0, b.1));
    let sliver: Vec<bool> = (0..n).map(|i| height(&part.tri(i as u32)) <= floor).collect();
    let slivers = sliver.iter().filter(|&&s| s).count();
    let normals: Vec<V3> = (0..n).map(|i| part.normal(i as u32)).collect();
    // The wall behind a sample of triangle `i`: the ray starts on the surface itself and sees
    // every triangle but its own and the slivers, so no wall is too thin to be met.
    let wall = |i: usize, p: &V3, dir: &V3| -> Option<(f64, u32)> {
        let (d, far) = part.ray_first_where(p, dir, 0.0, |it| it as usize != i && !sliver[it as usize])?;
        // The far face must be an exit that looks back at the sample.
        (dot(part.normal(far), *dir) >= cos_min).then_some((d, far))
    };
    let limit2 = (1.5 * spacing) * (1.5 * spacing);
    // (thickness, tri, sample, far tri), samples, wall samples
    type Found = (Option<(f64, u32, V3, u32)>, usize, usize);
    // `bound`: a thickness known to exist somewhere (from the first pass). A piece whose own
    // sample is thicker than that by more than the wall can thin across the piece is left whole.
    let work = |range: std::ops::Range<usize>, bound: Option<f64>| -> Found {
        let mut best: Option<(f64, u32, V3, u32)> = None;
        let (mut count, mut walls) = (0usize, 0usize);
        let mut stack: Vec<([V3; 3], u32)> = Vec::new();
        for i in range {
            let t = part.tri(i as u32);
            let nrm = unit(tri_normal(&t));
            if nrm == [0.0; 3] || sliver[i] {
                continue;
            }
            let dir = scale(nrm, -1.0);
            stack.clear();
            stack.push((t, 0));
            while let Some((t, depth)) = stack.pop() {
                let l = [dot(sub(t[1], t[0]), sub(t[1], t[0])), dot(sub(t[2], t[1]), sub(t[2], t[1])), dot(sub(t[0], t[2]), sub(t[0], t[2]))];
                let k = if l[0] >= l[1] && l[0] >= l[2] {
                    0
                } else if l[1] >= l[2] {
                    1
                } else {
                    2
                };
                let leaf = l[k] <= limit2 || depth >= 24;
                let Some(limit) = bound else {
                    // first pass: one sample per triangle
                    let p = scale(add(add(t[0], t[1]), t[2]), 1.0 / 3.0);
                    count += 1;
                    if let Some((d, far)) = wall(i, &p, &dir) {
                        walls += 1;
                        if best.map_or(true, |b| d < b.0) {
                            best = Some((d, i as u32, p, far));
                        }
                    }
                    continue;
                };
                let p = scale(add(add(t[0], t[1]), t[2]), 1.0 / 3.0);
                count += 1;
                let hit = wall(i, &p, &dir);
                if let Some((d, far)) = hit {
                    walls += 1;
                    if best.map_or(true, |b| d < b.0) {
                        best = Some((d, i as u32, p, far));
                    }
                }
                if leaf {
                    continue;
                }
                let least = limit.min(best.map_or(f64::INFINITY, |b| b.0));
                if least.is_finite() {
                    // Nothing that could be a wall for this piece lies within `least` behind
                    // it: no face that looks back at it reaches into the space it sweeps.
                    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                    for v in &t {
                        for k in 0..3 {
                            let e = v[k] + dir[k] * least;
                            lo[k] = lo[k].min(v[k]).min(e);
                            hi[k] = hi[k].max(v[k]).max(e);
                        }
                    }
                    let mut any = false;
                    part.in_box(&(lo, hi), |j| any = any || (j as usize != i && !sliver[j as usize] && dot(normals[j as usize], dir) >= cos_min));
                    if !any {
                        continue;
                    }
                }
                if let Some((d, far)) = hit {
                    // Against the face it met, the wall thins by the tangent of the angle
                    // between the two faces per mm: not at all between parallel faces.
                    let c = dot(part.normal(far), dir).clamp(-1.0, 1.0);
                    let slope = (1.0 - c * c).max(0.0).sqrt() / c.max(1e-9);
                    let reach = dist(p, t[0]).max(dist(p, t[1])).max(dist(p, t[2]));
                    if d - slope * reach * (1.0 + 1e-9) >= least {
                        continue;
                    }
                }
                let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                let m = mid(a, b);
                stack.push(([a, m, c], depth + 1));
                stack.push(([m, b, c], depth + 1));
            }
        }
        (best, count, walls)
    };
    let threads = if opts.threads == 0 { std::thread::available_parallelism().map_or(1, |x| x.get()) } else { opts.threads };
    let threads = threads.min(n / 256).max(1);
    let chunk = n.div_ceil(threads);
    let run = |bound: Option<f64>| -> Vec<Found> {
        if threads == 1 {
            vec![work(0..n, bound)]
        } else {
            std::thread::scope(|s| {
                let hs: Vec<_> = (0..threads)
                    .map(|k| {
                        let work = &work;
                        s.spawn(move || work((k * chunk).min(n)..((k + 1) * chunk).min(n), bound))
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().expect("thickness worker panicked")).collect()
            })
        }
    };
    let first = run(None).into_iter().filter_map(|f| f.0.map(|b| b.0)).fold(f64::INFINITY, f64::min);
    let parts = run(Some(first));
    let mut best: Option<(f64, u32, V3, u32)> = None;
    let (mut count, mut walls) = (0, 0);
    // Chunks are in triangle order and ties keep the earlier one: the same answer on any machine.
    for (b, c, w) in parts {
        count += c;
        walls += w;
        if let Some(b) = b {
            if best.map_or(true, |x| b.0 < x.0) {
                best = Some(b);
            }
        }
    }
    let Some((d, tri, at, far)) = best else {
        return Err(Unknown::NoWalls(format!("none of {count} samples faces an opposing wall within {} degrees", opts.max_taper_deg)));
    };
    let dir = scale(part.normal(tri), -1.0);
    Ok(Thickness {
        thickness: d,
        at,
        opposite: add(at, scale(dir, d)),
        tri,
        opposite_tri: far,
        src: part.source(tri),
        opposite_src: part.source(far),
        spacing,
        samples: count,
        wall_samples: walls,
        max_taper_deg: opts.max_taper_deg,
        floor,
        slivers,
    })
}

/// Result of [`thickness_2d`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thickness2d {
    /// Thinnest stroke found, in the units of the input.
    pub thickness: f64,
    pub at: [f64; 2],
    pub opposite: [f64; 2],
    /// Loop and segment the sample lies on.
    pub contour: usize,
    pub segment: usize,
    pub spacing: f64,
    pub samples: usize,
    pub wall_samples: usize,
    pub max_taper_deg: f64,
}

/// Thinnest stroke of a 2D shape given as closed contours (outer boundaries and holes, in any
/// order and direction; the inside is decided by the even-odd rule).
///
/// Method: the same as in 3D, one dimension down. Each contour segment is sampled every
/// `spacing`; a ray across the segment finds which side is inside (an odd number of crossings)
/// and the distance to the first contour it meets there. The pair counts as a stroke only when
/// the two edges are parallel within `max_taper_deg`, so corners do not report zero.
pub fn thickness_2d(contours: &[Vec<[f64; 2]>], opts: &ThicknessOptions) -> Result<Thickness2d, Unknown> {
    // Segments: (a, b, contour, index).
    let mut segs: Vec<([f64; 2], [f64; 2], usize, usize)> = Vec::new();
    for (ci, c) in contours.iter().enumerate() {
        if c.len() < 3 {
            continue;
        }
        for i in 0..c.len() {
            let (a, b) = (c[i], c[(i + 1) % c.len()]);
            if a != b {
                if !(a[0].is_finite() && a[1].is_finite()) {
                    return Err(Unknown::Unsupported("a contour has a non-finite coordinate".into()));
                }
                segs.push((a, b, ci, i));
            }
        }
    }
    if segs.is_empty() {
        return Err(Unknown::Empty("shape"));
    }
    let boxes: Vec<Aabb> = segs
        .iter()
        .map(|s| ([s.0[0].min(s.1[0]), s.0[1].min(s.1[1]), 0.0], [s.0[0].max(s.1[0]), s.0[1].max(s.1[1]), 0.0]))
        .collect();
    let tree = Tree::build(&boxes);
    let (lo, hi) = tree.root_box().unwrap();
    let reach = dist(lo, hi) * 2.0 + 1.0;
    let mut length = 0.0;
    for s in &segs {
        length += ((s.1[0] - s.0[0]).powi(2) + (s.1[1] - s.0[1]).powi(2)).sqrt();
    }
    let spacing = match opts.spacing {
        Some(s) if s > 0.0 && s.is_finite() => s,
        Some(_) => return Err(Unknown::Unsupported("spacing must be positive".into())),
        None => (dist(lo, hi) / 400.0).max(length / 2.0e6).max(1e-9),
    };
    let cos_min = opts.max_taper_deg.to_radians().cos();
    // Crossings of the ray p + t n (t > 0) with every other segment: (count, nearest t, its segment).
    let cast = |p: [f64; 2], n: [f64; 2], own: usize| -> (usize, Option<(f64, usize)>) {
        let mut count = 0;
        let mut near: Option<(f64, usize)> = None;
        tree.along_ray(&[p[0], p[1], 0.0], &[n[0], n[1], 0.0], reach, |i| {
            if i as usize == own {
                return;
            }
            let (a, b, _, _) = segs[i as usize];
            // Side of each end relative to the ray's line; half-open so a shared vertex counts once.
            let sa = (a[0] - p[0]) * n[1] - (a[1] - p[1]) * n[0];
            let sb = (b[0] - p[0]) * n[1] - (b[1] - p[1]) * n[0];
            if (sa > 0.0) == (sb > 0.0) {
                return;
            }
            let f = sa / (sa - sb);
            let x = [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f];
            let t = (x[0] - p[0]) * n[0] + (x[1] - p[1]) * n[1];
            if t > 0.0 {
                count += 1;
                if near.map_or(true, |m| t < m.0 || (t == m.0 && (i as usize) < m.1)) {
                    near = Some((t, i as usize));
                }
            }
        });
        (count, near)
    };
    let mut best: Option<(f64, usize, [f64; 2], [f64; 2])> = None;
    let (mut count, mut walls) = (0usize, 0usize);
    for (si, &(a, b, _, _)) in segs.iter().enumerate() {
        let d = [b[0] - a[0], b[1] - a[1]];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        let left = [-d[1] / len, d[0] / len];
        let k = ((len / spacing).ceil() as usize).max(1);
        for j in 0..k {
            let f = (j as f64 + 0.5) / k as f64;
            let p = [a[0] + d[0] * f, a[1] + d[1] * f];
            count += 1;
            let (cl, nl) = cast(p, left, si);
            let (cr, nr) = cast(p, [-left[0], -left[1]], si);
            // Exactly one side is inside; anything else is a sample on a degenerate spot.
            let (n, near) = match (cl % 2 == 1, cr % 2 == 1) {
                (true, false) => (left, nl),
                (false, true) => ([-left[0], -left[1]], nr),
                _ => continue,
            };
            let Some((t, other)) = near else { continue };
            let (oa, ob, _, _) = segs[other];
            let od = [ob[0] - oa[0], ob[1] - oa[1]];
            let ol = (od[0] * od[0] + od[1] * od[1]).sqrt();
            // Parallel edges: the far edge's normal lines up with the ray.
            if ((-od[1] * n[0] + od[0] * n[1]) / ol).abs() < cos_min {
                continue;
            }
            walls += 1;
            if best.map_or(true, |m| t < m.0) {
                best = Some((t, si, p, [p[0] + n[0] * t, p[1] + n[1] * t]));
            }
        }
    }
    let Some((t, si, at, opposite)) = best else {
        return Err(Unknown::NoWalls(format!("none of {count} samples faces an opposing edge within {} degrees", opts.max_taper_deg)));
    };
    Ok(Thickness2d { thickness: t, at, opposite, contour: segs[si].2, segment: segs[si].3, spacing, samples: count, wall_samples: walls, max_taper_deg: opts.max_taper_deg })
}
