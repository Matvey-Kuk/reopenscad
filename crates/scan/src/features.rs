//! Feature listing for `reopenscad scan FILE`: flat faces, cylinders and holes, principal axes,
//! each as a line of code that can be pasted into a design, and the text report.

use crate::fit::{fit_cylinder, fit_plane, FitOptions};
use crate::import::CleanReport;
use crate::linalg::*;
use crate::pose::{dominant_planes, euler_deg, num, PoseProposal};
use crate::query::points;
use reopenscad_analysis::MeshIndex;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FeatureOptions {
    /// Points spread over the surface to look for features in.
    pub samples: usize,
    pub max_planes: usize,
    pub max_cylinders: usize,
    /// Look only at the surface inside this box. All the points go there, so details too
    /// small to be found over the whole scan (screw heads, small bosses) are found.
    pub within: Option<crate::query::Region>,
}

impl Default for FeatureOptions {
    fn default() -> Self {
        FeatureOptions { samples: 300_000, max_planes: 12, max_cylinders: 24, within: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaneFeature {
    /// Outward unit normal; the plane is `normal . x = offset`.
    pub normal: V3,
    pub offset: f64,
    /// Centre of the face's samples, and the size of their bounding rectangle in the plane.
    pub centre: V3,
    pub size: [f64; 2],
    /// Area of scan surface on the plane, mm2. Separate patches at one level count together.
    pub area: f64,
    pub rms: f64,
    /// Angles of a frame at `centre` whose Z is the normal and whose X is the face's long side.
    pub rotate_deg: V3,
}

/// What a round surface is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoundKind {
    /// Surface all the way round, facing the axis.
    Hole,
    /// Surface all the way round, facing away from the axis.
    Post,
    /// Part of the way round, facing the axis: a fillet or an inside corner.
    InsideRound,
    /// Part of the way round, facing away: a rounded edge or an outside corner.
    OutsideRound,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CylinderFeature {
    pub axis: V3,
    /// Ends of the surface found, on the axis.
    pub ends: [V3; 2],
    /// Diameter at the middle, and at the two ends (they differ on a drafted surface).
    pub d: f64,
    pub d_ends: [f64; 2],
    /// Half-angle of the cone, degrees; 0 for a straight cylinder. Positive when the diameter
    /// grows along `axis`.
    pub draft_deg: f64,
    /// Length along the axis.
    pub depth: f64,
    /// True when the surface faces the axis (a hole or an inside corner), false for a post or
    /// an outside corner.
    pub hole: bool,
    pub kind: RoundKind,
    /// How much of the way round has surface, degrees. A rounded corner shows about 90.
    pub arc_deg: f64,
    pub area: f64,
    pub rms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrincipalAxes {
    /// Centre of the surface (area-weighted).
    pub centre: V3,
    /// Unit directions, longest spread first.
    pub axes: [V3; 3],
    /// Extent of the surface along each (the outermost 0.1% of it set aside).
    pub extent: [f64; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Features {
    /// Largest area first.
    pub planes: Vec<PlaneFeature>,
    pub planes_left_out: usize,
    pub cylinders: Vec<CylinderFeature>,
    pub cylinders_left_out: usize,
    pub axes: PrincipalAxes,
    /// Points used and the distance between neighbours, mm. Features much smaller than a few
    /// spacings are not found.
    pub samples: usize,
    pub spacing: f64,
}

fn frame_angles(x: V3, y: V3, z: V3) -> V3 {
    // The frame's rotation has x, y, z as its columns.
    euler_deg(&[[x[0], y[0], z[0]], [x[1], y[1], z[1]], [x[2], y[2], z[2]]])
}

/// Lists the flat faces, the cylinders and holes, and the principal axes of a mesh, in the
/// mesh's coordinates (pose a scan first to get them in the design's).
///
/// Flat faces: surface normals are binned to find the directions much of the surface faces;
/// along each, levels where points pile up within 0.6 mm are faces, each refined by a robust
/// plane fit; a strip whose two halves face more than 4 degrees apart, or that is more than
/// four times rougher than the largest face (and rougher than 0.05 mm rms), is part of a round
/// wall and is left for the cylinders. Cylinders: along each face normal and principal axis, pairs of nearby points
/// whose normals are square to that axis vote for the circle they would share; the most voted
/// circles are checked against all points and refined by a robust cylinder fit.
pub fn features(index: &MeshIndex, o: &FeatureOptions) -> Result<Features, String> {
    let set = points(index, o.within.as_ref(), o.samples.max(1000));
    if set.len() < 100 {
        return Err("the mesh has too little surface to look for features".into());
    }
    let pos = set.positions_f64();
    let nrm = set.normals_f64();
    let each = set.area / set.len() as f64;
    let spacing = each.sqrt();
    let fo = FitOptions::default();

    // Principal axes.
    let mut centre = [0.0; 3];
    for p in &pos {
        centre = add(centre, *p);
    }
    centre = scale(centre, 1.0 / pos.len() as f64);
    let mut m = [[0.0; 3]; 3];
    for p in &pos {
        let d = sub(*p, centre);
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += d[i] * d[j];
            }
        }
    }
    let (_, vecs) = eig3(m);
    let mut ax = [vecs[2], vecs[1], vecs[0]];
    for a in &mut ax {
        let k = (0..3).max_by(|&i, &j| a[i].abs().total_cmp(&a[j].abs())).unwrap();
        if a[k] < 0.0 {
            *a = scale(*a, -1.0);
        }
    }
    // Extents from the surface points with the outermost 0.1% set aside, so that stray specks
    // do not count.
    let mut extent = [0.0; 3];
    for (k, a) in ax.iter().enumerate() {
        let mut v: Vec<f64> = pos.iter().map(|p| dot(*p, *a)).collect();
        let (n, t) = (v.len(), v.len() / 1000);
        let lo = *v.select_nth_unstable_by(t, |a, b| a.total_cmp(b)).1;
        let hi = *v.select_nth_unstable_by(n - 1 - t, |a, b| a.total_cmp(b)).1;
        extent[k] = hi - lo;
    }
    let axes = PrincipalAxes { centre, axes: ax, extent };

    // Flat faces.
    let mut used = vec![false; pos.len()];
    let mut planes = Vec::new();
    let mut flatness: Option<f64> = None;
    for (dir, _, _, ids) in dominant_planes(&pos, &nrm, 40, 0.6) {
        let member: Vec<V3> = ids.iter().filter(|&&i| !used[i as usize]).map(|&i| pos[i as usize]).collect();
        if member.len() < 30 {
            continue;
        }
        let Ok(f) = fit_plane(&member, None, &fo) else { continue };
        // The first face found is the largest: it shows how flat a flat face of this mesh is.
        // Strips of round walls fill their slab and are several times rougher.
        let flat = *flatness.get_or_insert(f.q.rms);
        if f.q.rms > (4.0 * flat).max(0.05) {
            continue;
        }
        let flip = dot(f.normal, dir) < 0.0;
        let normal = if flip { scale(f.normal, -1.0) } else { f.normal };
        let offset = if flip { -f.offset } else { f.offset };
        // Everything on the fitted plane that faces its way belongs to the face, also beyond
        // the slab it was found in (a drafted wall leaves a level slab after a few mm).
        let lim = (4.0 * f.q.sigma).max(0.05);
        let facing = 20f64.to_radians().cos();
        let all: Vec<u32> = (0..pos.len() as u32).filter(|&i| !used[i as usize] && (dot(normal, pos[i as usize]) - offset).abs() <= lim && dot(nrm[i as usize], normal) >= facing).collect();
        if all.len() < 30 {
            continue;
        }
        let (mut c, mut lo, mut hi) = ([0.0; 3], [f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for &i in &all {
            c = add(c, pos[i as usize]);
        }
        c = scale(c, 1.0 / all.len() as f64);
        c = sub(c, scale(normal, dot(normal, c) - offset));
        let x = unit(sub(f.u, scale(normal, dot(f.u, normal))));
        let y = cross(normal, x);
        // A strip of a round wall also lies within a thin slab, but its surface turns from one
        // side to the other: the mean normals of the two halves of a flat face agree.
        let mut curved = false;
        for d in [x, y] {
            let (mut a, mut b) = ([0.0; 3], [0.0; 3]);
            for &i in &all {
                if dot(sub(pos[i as usize], c), d) < 0.0 {
                    a = add(a, nrm[i as usize]);
                } else {
                    b = add(b, nrm[i as usize]);
                }
            }
            curved |= dot(unit(a), unit(b)) < 4f64.to_radians().cos();
        }
        if curved {
            continue;
        }
        for &i in &all {
            used[i as usize] = true;
        }
        for &i in &all {
            let e = sub(pos[i as usize], c);
            let q = [dot(e, x), dot(e, y)];
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        planes.push(PlaneFeature { normal, offset, centre: c, size: [hi[0] - lo[0], hi[1] - lo[1]], area: all.len() as f64 * each, rms: f.q.rms, rotate_deg: frame_angles(x, y, normal) });
    }
    planes.sort_by(|a, b| b.area.total_cmp(&a.area));

    // Cylinders, along the face normals and the principal axes.
    let mut dirs: Vec<V3> = Vec::new();
    for d in planes.iter().map(|p| p.normal).chain(ax) {
        if dirs.iter().all(|e| dot(*e, d).abs() < 10f64.to_radians().cos()) {
            dirs.push(d);
        }
        if dirs.len() >= 5 {
            break;
        }
    }
    let mut cylinders = Vec::new();
    for a in dirs {
        find_cylinders(&pos, &nrm, a, &mut used, each, spacing, &mut cylinders);
    }
    merge_rounds(&pos, &nrm, each, &mut cylinders);
    let mut cylinders: Vec<CylinderFeature> = cylinders.into_iter().map(|c| c.0).collect();
    cylinders.sort_by(|a, b| b.area.total_cmp(&a.area));
    let planes_left_out = planes.len().saturating_sub(o.max_planes);
    planes.truncate(o.max_planes);
    let cylinders_left_out = cylinders.len().saturating_sub(o.max_cylinders);
    cylinders.truncate(o.max_cylinders);
    Ok(Features { planes, planes_left_out, cylinders, cylinders_left_out, axes, samples: pos.len(), spacing })
}

fn find_cylinders(pos: &[V3], nrm: &[V3], a: V3, used: &mut [bool], each: f64, spacing: f64, out: &mut Vec<(CylinderFeature, Vec<u32>)>) {
    let (e1, e2) = basis(a);
    let lim = 12f64.to_radians().sin();
    let cand: Vec<u32> = (0..pos.len() as u32).filter(|&i| !used[i as usize] && nrm[i as usize] != [0.0; 3] && dot(nrm[i as usize], a).abs() < lim).collect();
    if cand.len() < 50 {
        return;
    }
    let q: Vec<V2> = cand.iter().map(|&i| [dot(pos[i as usize], e1), dot(pos[i as usize], e2)]).collect();
    let mn: Vec<V2> = cand
        .iter()
        .map(|&i| {
            let n = [dot(nrm[i as usize], e1), dot(nrm[i as usize], e2)];
            let l = (n[0] * n[0] + n[1] * n[1]).sqrt();
            [n[0] / l, n[1] / l]
        })
        .collect();
    // Votes: (centre, radius, faces the axis) from pairs of neighbours.
    let mut votes: Vec<((i64, i64, i32, bool), [f64; 3])> = Vec::new();
    let mut rng = Rng(7);
    for cell in [3.0f64, 10.0, 30.0] {
        let cell = cell.max(3.0 * spacing);
        let key = |i: usize| {
            let p = pos[cand[i] as usize];
            ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64, (p[2] / cell).floor() as i64)
        };
        let mut order: Vec<u32> = (0..cand.len() as u32).collect();
        order.sort_by_key(|&i| key(i as usize));
        let mut start = vec![0u32; cand.len()];
        let mut end = vec![0u32; cand.len()];
        let mut s = 0;
        while s < order.len() {
            let mut e = s;
            while e < order.len() && key(order[e] as usize) == key(order[s] as usize) {
                e += 1;
            }
            for k in s..e {
                start[order[k] as usize] = s as u32;
                end[order[k] as usize] = e as u32;
            }
            s = e;
        }
        for _ in 0..(cand.len() * 2).min(200_000) {
            let i = rng.below(cand.len());
            let (s, e) = (start[i] as usize, end[i] as usize);
            if e - s < 2 {
                continue;
            }
            let j = order[s + rng.below(e - s)] as usize;
            if i == j {
                continue;
            }
            let det = mn[i][0] * mn[j][1] - mn[i][1] * mn[j][0];
            if det.abs() < 0.17 {
                continue;
            }
            let d = [q[j][0] - q[i][0], q[j][1] - q[i][1]];
            let si = (d[0] * mn[j][1] - d[1] * mn[j][0]) / det;
            let sj = (d[0] * mn[i][1] - d[1] * mn[i][0]) / det;
            if si * sj <= 0.0 {
                continue;
            }
            let (ri, rj) = (si.abs(), sj.abs());
            let r = 0.5 * (ri + rj);
            if (ri - rj).abs() > 0.1 * r + 0.2 || !(0.5..=1000.0).contains(&r) {
                continue;
            }
            let c = [q[i][0] + si * mn[i][0], q[i][1] + si * mn[i][1]];
            let rb = (r.ln() / 1.1f64.ln()).round() as i32;
            let quantum = (0.08 * 1.1f64.powi(rb)).max(0.4);
            votes.push((((c[0] / quantum).round() as i64, (c[1] / quantum).round() as i64, rb, si > 0.0), [c[0], c[1], r]));
        }
    }
    votes.sort_by(|x, y| x.0.cmp(&y.0));
    let mut groups: Vec<(usize, [f64; 3], bool)> = Vec::new();
    let mut s = 0;
    while s < votes.len() {
        let mut e = s;
        let mut sum = [0.0; 3];
        while e < votes.len() && votes[e].0 == votes[s].0 {
            for k in 0..3 {
                sum[k] += votes[e].1[k];
            }
            e += 1;
        }
        let n = (e - s) as f64;
        groups.push((e - s, [sum[0] / n, sum[1] / n, sum[2] / n], votes[s].0 .3));
        s = e;
    }
    groups.sort_by(|x, y| y.0.cmp(&x.0).then(x.1[2].total_cmp(&y.1[2])));
    for (count, c, faces_axis) in groups.into_iter().take(80) {
        if count < 8 {
            break;
        }
        let r = c[2];
        let tol = (0.05 * r).max(0.4);
        let mut member: Vec<(f64, u32)> = Vec::new();
        for (k, &i) in cand.iter().enumerate() {
            if used[i as usize] {
                continue;
            }
            let d = [c[0] - q[k][0], c[1] - q[k][1]];
            let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
            if (l - r).abs() > tol || l == 0.0 {
                continue;
            }
            let along = (d[0] * mn[k][0] + d[1] * mn[k][1]) / l;
            if (faces_axis && along > 0.9) || (!faces_axis && along < -0.9) {
                member.push((dot(pos[i as usize], a), i));
            }
        }
        if member.len() < 25 {
            continue;
        }
        // The longest run along the axis without a gap.
        member.sort_by(|x, y| x.0.total_cmp(&y.0));
        let gap = (4.0 * spacing).max(1.5);
        let (mut best, mut s) = ((0, 0), 0);
        for e in 1..=member.len() {
            if e == member.len() || member[e].0 - member[e - 1].0 > gap {
                if e - s > best.1 - best.0 {
                    best = (s, e);
                }
                s = e;
            }
        }
        let run = &member[best.0..best.1];
        if run.len() < 25 {
            continue;
        }
        let run_ids: Vec<u32> = run.iter().map(|m| m.1).collect();
        let Some(f) = fit_round(pos, nrm, &run_ids, a) else { continue };
        if f.q.rms > (0.03 * r).max(0.1) || dot(f.axis, a).abs() < 10f64.to_radians().cos() || (0.5 * f.d - r).abs() > 0.25 * r + 0.5 {
            continue;
        }
        // Everything on the fitted surface that faces the right way belongs to it.
        let slope = f.draft_deg.to_radians().tan();
        let lim = (4.0 * f.q.sigma).max(0.15);
        let on = |i: u32| -> Option<f64> {
            let e = sub(pos[i as usize], f.point);
            let t = dot(e, f.axis);
            let radial = sub(e, scale(f.axis, t));
            let rho = norm(radial);
            if rho == 0.0 || (rho - (0.5 * f.d + slope * t)).abs() > lim {
                return None;
            }
            let along = -dot(nrm[i as usize], radial) / rho;
            ((faces_axis && along > 0.9) || (!faces_axis && along < -0.9)).then_some(t)
        };
        let mut all: Vec<(f64, u32)> = cand.iter().filter(|&&i| !used[i as usize]).filter_map(|&i| on(i).map(|t| (t, i))).collect();
        all.sort_by(|x, y| x.0.total_cmp(&y.0));
        // The run along the axis that holds the middle of the fitted points.
        let (mut s, mut best) = (0, (0, 0));
        for e in 1..=all.len() {
            if e == all.len() || all[e].0 - all[e - 1].0 > gap {
                if all[s].0 <= 0.0 && all[e - 1].0 >= 0.0 || (best == (0, 0) && e - s > best.1 - best.0) {
                    best = (s, e);
                }
                s = e;
            }
        }
        let all = &all[best.0..best.1];
        if all.len() < 25 {
            continue;
        }
        for m in all {
            used[m.1 as usize] = true;
        }
        let ids: Vec<u32> = all.iter().map(|m| m.1).collect();
        if let Some(feature) = describe_round(pos, nrm, &ids, f, faces_axis, each) {
            out.push((feature, ids));
        }
    }
}

/// The listed numbers of a cylinder or cone from its fit and the points on it.
fn describe_round(pos: &[V3], _nrm: &[V3], ids: &[u32], f: crate::fit::CylinderFit, hole: bool, each: f64) -> Option<CylinderFeature> {
    let slope = f.draft_deg.to_radians().tan();
    let mut seen = [false; 72];
    let (e1, e2) = basis(f.axis);
    let (mut t0, mut t1) = (f64::INFINITY, f64::NEG_INFINITY);
    for &i in ids {
        let e = sub(pos[i as usize], f.point);
        let t = dot(e, f.axis);
        t0 = t0.min(t);
        t1 = t1.max(t);
        seen[((dot(e, e2).atan2(dot(e, e1)).to_degrees().rem_euclid(360.0) / 5.0) as usize).min(71)] = true;
    }
    if !(t1 > t0) {
        return None;
    }
    let arc = seen.iter().filter(|&&x| x).count() as f64 * 5.0;
    let kind = match (hole, arc >= 300.0) {
        (true, true) => RoundKind::Hole,
        (false, true) => RoundKind::Post,
        (true, false) => RoundKind::InsideRound,
        (false, false) => RoundKind::OutsideRound,
    };
    Some(CylinderFeature {
        axis: f.axis,
        ends: [add(f.point, scale(f.axis, t0)), add(f.point, scale(f.axis, t1))],
        d: f.d + slope * (t0 + t1),
        d_ends: [f.d + 2.0 * slope * t0, f.d + 2.0 * slope * t1],
        draft_deg: f.draft_deg,
        depth: t1 - t0,
        hole,
        kind,
        arc_deg: arc,
        area: ids.len() as f64 * each,
        rms: f.q.rms,
    })
}

/// Straight cylinder through the points, or a cone when the draft is significant: the cone must
/// fit clearly better and lean more than 0.3 degrees.
fn fit_round(pos: &[V3], nrm: &[V3], ids: &[u32], hint: V3) -> Option<crate::fit::CylinderFit> {
    let fo = FitOptions { min_coverage: Some(0.15), ..FitOptions::default() };
    let pts: Vec<V3> = ids.iter().map(|&i| pos[i as usize]).collect();
    let nrs: Vec<V3> = ids.iter().map(|&i| nrm[i as usize]).collect();
    let mut f = fit_cylinder(&pts, Some(&nrs), Some(hint), false, &fo).ok()?;
    if let Ok(c) = fit_cylinder(&pts, Some(&nrs), Some(hint), true, &fo) {
        if c.q.rms < 0.75 * f.q.rms && c.draft_deg.abs() > 0.3 {
            f = c;
        }
    }
    Some(f)
}

/// Joins pieces of one cylinder or cone found separately: same side, axes within 3 degrees and
/// on one line, diameters equal within the fit's uncertainty, and touching along the axis. The
/// joined points are fitted again, and the join is kept only if that fit is as good.
fn merge_rounds(pos: &[V3], nrm: &[V3], each: f64, found: &mut Vec<(CylinderFeature, Vec<u32>)>) {
    loop {
        let mut joined = false;
        'pairs: for i in 0..found.len() {
            for j in i + 1..found.len() {
                let (a, b) = (&found[i].0, &found[j].0);
                let r = 0.25 * (a.d + b.d);
                if a.hole != b.hole || dot(a.axis, b.axis).abs() < 3f64.to_radians().cos() {
                    continue;
                }
                let tol = (0.08 * r).max(0.3) + 2.0 * (a.rms + b.rms);
                // Diameters compared where the two meet along the axis.
                let mid_b = scale(add(b.ends[0], b.ends[1]), 0.5);
                let e = sub(mid_b, a.ends[0]);
                let t = dot(e, a.axis);
                let off = norm(sub(e, scale(a.axis, t)));
                let slope = a.draft_deg.to_radians().tan();
                let da_at_b = a.d_ends[0] + 2.0 * slope * t;
                if off > tol || (da_at_b - b.d).abs() > 2.0 * tol {
                    continue;
                }
                let (b0, b1) = (dot(sub(b.ends[0], a.ends[0]), a.axis), dot(sub(b.ends[1], a.ends[0]), a.axis));
                let (blo, bhi) = (b0.min(b1), b0.max(b1));
                let gap = blo.max(0.0) - bhi.min(a.depth);
                if gap > (0.25 * a.depth.min(b.depth)).max(3.0) {
                    continue;
                }
                let mut ids = found[i].1.clone();
                ids.extend_from_slice(&found[j].1);
                let Some(f) = fit_round(pos, nrm, &ids, a.axis) else { continue };
                if f.q.rms > 1.5 * a.rms.max(b.rms).max(0.05) {
                    continue;
                }
                let Some(feature) = describe_round(pos, nrm, &ids, f, a.hole, each) else { continue };
                found[i] = (feature, ids);
                found.remove(j);
                joined = true;
                break 'pairs;
            }
        }
        if !joined {
            return;
        }
    }
}

fn v3(p: V3) -> String {
    format!("[{}, {}, {}]", num(p[0]), num(p[1]), num(p[2]))
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl Features {
    /// Ready-to-paste lines, largest features first.
    pub fn code(&self) -> String {
        let mut s = String::new();
        s += &format!("// flat faces, largest first: a frame at the face's centre, Z along its outward normal\n");
        for (i, p) in self.planes.iter().enumerate() {
            s += &format!(
                "plane_{} = frame({}, {});  // {} mm2, {} x {} mm, normal {}, offset {}, rms {}\n",
                i + 1,
                v3(p.centre),
                v3(p.rotate_deg),
                num1(p.area),
                num1(p.size[0]),
                num1(p.size[1]),
                v3(p.normal),
                num(p.offset),
                num(p.rms)
            );
        }
        if self.planes_left_out > 0 {
            s += &format!("// ... {} smaller flat faces not shown\n", self.planes_left_out);
        }
        if self.planes.is_empty() {
            s += "// none found\n";
        }
        let draft = |c: &CylinderFeature| if c.draft_deg != 0.0 { format!(", a cone: draft {} deg, d {} to {}", num(c.draft_deg.abs()), num(c.d_ends[0]), num(c.d_ends[1])) } else { String::new() };
        s += "// holes and posts (surface all the way round), largest first\n";
        let (mut holes, mut posts, mut rounds) = (0, 0, 0);
        for c in self.cylinders.iter().filter(|c| matches!(c.kind, RoundKind::Hole | RoundKind::Post)) {
            let name = if c.kind == RoundKind::Hole {
                holes += 1;
                format!("hole_{holes}")
            } else {
                posts += 1;
                format!("post_{posts}")
            };
            s += &format!("{name} = cylinder(from={}, to={}, d={});  // {}{}, depth {}, axis {}, rms {}\n", v3(c.ends[0]), v3(c.ends[1]), num(c.d), if c.hole { "hole" } else { "post" }, draft(c), num(c.depth), v3(c.axis), num(c.rms));
        }
        if holes + posts == 0 {
            s += "// none found\n";
        }
        s += "// fillets, rounded edges and corners (part of the way round), largest first\n";
        for c in self.cylinders.iter().filter(|c| matches!(c.kind, RoundKind::InsideRound | RoundKind::OutsideRound)) {
            rounds += 1;
            s += &format!(
                "round_{rounds} = cylinder(from={}, to={}, d={});  // {} round, r {}, {:.0} deg of arc{}, length {}, axis {}, rms {}\n",
                v3(c.ends[0]),
                v3(c.ends[1]),
                num(c.d),
                if c.hole { "inside" } else { "outside" },
                num(0.5 * c.d),
                c.arc_deg,
                draft(c),
                num(c.depth),
                v3(c.axis),
                num(c.rms)
            );
        }
        if rounds == 0 {
            s += "// none found\n";
        }
        if self.cylinders_left_out > 0 {
            s += &format!("// ... {} smaller round surfaces not shown\n", self.cylinders_left_out);
        }
        let a = &self.axes;
        s += &format!(
            "// principal axes: a frame at the surface's centre, X along the longest spread\naxes = frame({}, {});  // extents {} x {} x {} mm along {}, {}, {}\n",
            v3(a.centre),
            v3(frame_angles(a.axes[0], a.axes[1], cross(a.axes[0], a.axes[1]))),
            num1(a.extent[0]),
            num1(a.extent[1]),
            num1(a.extent[2]),
            v3(a.axes[0]),
            v3(a.axes[1]),
            v3(a.axes[2])
        );
        s
    }
}

fn num1(x: f64) -> String {
    let s = format!("{:.1}", x);
    if s == "-0.0" {
        "0.0".into()
    } else {
        s
    }
}

/// The text `reopenscad scan FILE` prints: size and state first, then holes, pose and features.
/// `posed` says whether the features were measured after applying a pose.
pub fn report_text(name: &str, r: &CleanReport, pose: Option<&PoseProposal>, features: Option<(&Features, bool)>) -> String {
    let size = sub(r.bounds.1, r.bounds.0);
    let mut s = format!(
        "{name}: {} x {} x {} mm, {} triangles, {}, {}\n",
        num1(size[0]),
        num1(size[1]),
        num1(size[2]),
        thousands(r.triangles),
        if r.components == 1 { "1 piece".to_string() } else { format!("{} pieces", thousands(r.components)) },
        if r.open_edges == 0 { "closed".to_string() } else { format!("open: {} holes with {} mm of open edge", thousands(r.boundary_loop_count), num1(r.open_length)) }
    );
    s += &format!("  bounds    {} to {}\n", v3(r.bounds.0), v3(r.bounds.1));
    s += &format!(
        "  surface   {} mm2; volume {}\n",
        num1(r.area),
        match r.volume {
            Some(v) => format!("{} mm3", num1(v)),
            None => "unknown, because the mesh is not closed".to_string(),
        }
    );
    s += &format!(
        "  cleaning  {} of {} triangles kept ({} degenerate and {} with broken numbers dropped), {} vertices after welding exact duplicates; nothing was filled or repaired\n",
        thousands(r.triangles),
        thousands(r.source_triangles),
        thousands(r.dropped_degenerate),
        thousands(r.dropped_nonfinite),
        thousands(r.vertices)
    );
    if r.components > 1 {
        let shown: Vec<String> = r.largest_components.iter().map(|&c| thousands(c)).collect();
        s += &format!("  pieces    {} triangles in the largest{}\n", shown.join(", "), if r.components > shown.len() { format!(" ({} smaller pieces not shown)", r.components - shown.len()) } else { String::new() });
    }
    if r.non_manifold_edges > 0 || r.inconsistent_edges > 0 {
        s += &format!("  edges     {} shared by more than two triangles, {} between triangles facing opposite ways\n", thousands(r.non_manifold_edges), thousands(r.inconsistent_edges));
    }
    if r.boundary_loop_count > 0 {
        let show = r.boundary_loops.len().min(8);
        s += "  holes     longest first (edge length, centre, span):\n";
        for l in &r.boundary_loops[..show] {
            let sp = sub(l.bounds.1, l.bounds.0);
            s += &format!("    {} mm around {}, spanning {} x {} x {} mm{}\n", num1(l.length), v3(l.centre), num1(sp[0]), num1(sp[1]), num1(sp[2]), if l.closed { "" } else { " (edge does not close on itself)" });
        }
        if r.boundary_loop_count > show {
            s += &format!("    ... {} smaller holes not shown\n", r.boundary_loop_count - show);
        }
        s += "    whether a hole is a real opening or missing scan data cannot be told from the mesh: ask\n";
    }
    if let Some(p) = pose {
        s += &format!(
            "  pose      {}   // proposal, confidence {}\n",
            p.code(),
            match p.confidence {
                crate::pose::Confidence::High => "high",
                crate::pose::Confidence::Medium => "medium",
                crate::pose::Confidence::Low => "low",
            }
        );
        for n in &p.notes {
            s += &format!("    - {n}\n");
        }
        if !p.question.is_empty() {
            s += &format!("    ask: {}\n", p.question);
        }
    }
    if let Some((f, posed)) = features {
        s += &format!("  features  in {} coordinates, from {} surface points {} mm apart (smaller details are not found):\n", if posed { "posed" } else { "the file's own" }, thousands(f.samples), num(f.spacing));
        for line in f.code().lines() {
            s += &format!("    {line}\n");
        }
    }
    s
}
