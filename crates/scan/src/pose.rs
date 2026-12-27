//! Pose proposals: how to turn and move a scan so that it stands the way a design would.
//!
//! A pose is `rotate=[rx, ry, rz]` (degrees, about the origin, X first, then Y, then Z) followed
//! by `move=[x, y, z]`, the same convention as `scan(file, rotate=, move=)`.

use crate::fit::{fit_plane, plane_through, FitOptions};
use crate::linalg::*;
use crate::query::points;
use reopenscad_analysis::{MeshIndex, Rigid};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    /// One large flat face and clearly straight walls.
    High,
    /// The flat face is clear but the turn about Z rests on weak evidence, or the reverse.
    Medium,
    /// Little flat surface: treat the proposal as a first guess.
    Low,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PoseProposal {
    pub rotate_deg: V3,
    pub mv: V3,
    /// The same pose as a rigid motion.
    pub rigid: Rigid,
    /// Area of the flat face put on Z = 0, mm2, and its share of the whole surface.
    pub plane_area: f64,
    pub plane_share: f64,
    /// How far the samples of that face lie from a perfect plane (rms, mm).
    pub plane_rms: f64,
    /// How clearly the walls line up with two perpendicular directions: 1 for a box, 0 for a
    /// round part.
    pub wall_alignment: f64,
    /// Empty space seen from the more open side over that seen from the other: about 1 for a
    /// plate, large for a tub.
    pub open_side_ratio: f64,
    pub confidence: Confidence,
    /// What the proposal rests on and what it cannot know.
    pub notes: Vec<String>,
    /// The proposal first, then the same scan the other way up. Empty when levelled on points.
    pub alternatives: Vec<PoseAlternative>,
    /// The question to put to the person, with both poses ready to paste.
    pub question: String,
}

/// One way the scan could stand.
#[derive(Clone, Debug, PartialEq)]
pub struct PoseAlternative {
    pub label: String,
    pub rotate_deg: V3,
    pub mv: V3,
    pub rigid: Rigid,
    pub evidence: String,
}

impl PoseAlternative {
    pub fn code(&self) -> String {
        format!("rotate=[{}, {}, {}], move=[{}, {}, {}]", num(self.rotate_deg[0]), num(self.rotate_deg[1]), num(self.rotate_deg[2]), num(self.mv[0]), num(self.mv[1]), num(self.mv[2]))
    }
}

impl PoseProposal {
    /// Ready to paste: `rotate=[...], move=[...]`.
    pub fn code(&self) -> String {
        format!("rotate=[{}, {}, {}], move=[{}, {}, {}]", num(self.rotate_deg[0]), num(self.rotate_deg[1]), num(self.rotate_deg[2]), num(self.mv[0]), num(self.mv[1]), num(self.mv[2]))
    }
}

/// A number with at most three decimals and no trailing zeros.
pub fn num(x: f64) -> String {
    let s = format!("{:.3}", x);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".into()
    } else {
        s.into()
    }
}

/// Angles `[rx, ry, rz]` in degrees with `m = Rz Ry Rx`.
pub fn euler_deg(m: &[[f64; 3]; 3]) -> V3 {
    let sy = (-m[2][0]).clamp(-1.0, 1.0);
    let ry = sy.asin();
    let (rx, rz) = if sy.abs() < 1.0 - 1e-12 { (m[2][1].atan2(m[2][2]), m[1][0].atan2(m[0][0])) } else { ((-m[1][2]).atan2(m[1][1]), 0.0) };
    [rx.to_degrees(), ry.to_degrees(), rz.to_degrees()]
}

/// The pose that maps direction `ex` to +X, `ey` to +Y, `ez` to +Z, then moves by `mv`,
/// expressed in the rotate-then-move convention and rounded to what is printed.
fn pose_from_axes(ex: V3, ey: V3, ez: V3, at: impl Fn(&Rigid) -> V3) -> (V3, V3, Rigid) {
    let m = [ex, ey, ez];
    let mut rot = euler_deg(&m);
    for r in &mut rot {
        *r = (*r * 1000.0).round() / 1000.0;
    }
    let turn = Rigid::move_rotate([0.0; 3], rot, [0.0; 3]);
    let mut mv = at(&turn);
    for x in &mut mv {
        *x = (*x * 1000.0).round() / 1000.0;
        if *x == 0.0 {
            *x = 0.0;
        }
    }
    (rot, mv, Rigid::move_rotate(mv, rot, [0.0; 3]))
}

/// The dominant flat face among samples: (unit normal, offset, share of samples).
pub(crate) fn dominant_planes(pos: &[V3], nrm: &[V3], max: usize, slab: f64) -> Vec<(V3, f64, f64, Vec<u32>)> {
    // Normals binned on a cube map, 16 x 16 per face.
    const N: usize = 16;
    let bin = |n: V3| -> usize {
        let k = (0..3).max_by(|&i, &j| n[i].abs().total_cmp(&n[j].abs())).unwrap();
        let face = 2 * k + (n[k] < 0.0) as usize;
        let (a, b) = (n[(k + 1) % 3] / n[k].abs(), n[(k + 2) % 3] / n[k].abs());
        let q = |x: f64| (((x + 1.0) * 0.5 * N as f64) as usize).min(N - 1);
        face * N * N + q(a) * N + q(b)
    };
    let mut hist = vec![0u32; 6 * N * N];
    for n in nrm {
        if *n != [0.0; 3] {
            hist[bin(*n)] += 1;
        }
    }
    let mut order: Vec<usize> = (0..hist.len()).filter(|&i| hist[i] > 0).collect();
    order.sort_by(|&a, &b| hist[b].cmp(&hist[a]).then(a.cmp(&b)));
    let cos_near = 20f64.to_radians().cos();
    let mut dirs: Vec<V3> = Vec::new();
    for &b in order.iter().take(48) {
        // Mean direction of the normals in this bin, then of all normals within 20 degrees.
        let mut d = [0.0; 3];
        for n in nrm {
            if *n != [0.0; 3] && bin(*n) == b {
                d = add(d, *n);
            }
        }
        let mut d = unit(d);
        for _ in 0..3 {
            let mut s = [0.0; 3];
            for n in nrm {
                if dot(*n, d) >= cos_near {
                    s = add(s, *n);
                }
            }
            d = unit(s);
        }
        if d != [0.0; 3] && dirs.iter().all(|e| dot(*e, d) < 12f64.to_radians().cos()) {
            dirs.push(d);
        }
        if dirs.len() >= 14 {
            break;
        }
    }
    // Along each direction, the offsets where samples pile up.
    let total = pos.len() as f64;
    let mut out: Vec<(V3, f64, f64, Vec<u32>)> = Vec::new();
    for d in dirs {
        let members: Vec<(f64, u32)> = (0..pos.len()).filter(|&i| dot(nrm[i], d) >= cos_near).map(|i| (dot(pos[i], d), i as u32)).collect();
        if members.is_empty() {
            continue;
        }
        let (lo, hi) = members.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, x| (m.0.min(x.0), m.1.max(x.0)));
        let w = slab * 0.5;
        let nb = (((hi - lo) / w).ceil() as usize + 1).min(4_000_000);
        let mut h = vec![0u32; nb];
        for (o, _) in &members {
            h[(((o - lo) / w) as usize).min(nb - 1)] += 1;
        }
        // Windows of three bins; take peaks greedily, clearing what each one claims.
        for _ in 0..4 {
            let win = |i: usize| h[i.saturating_sub(1)..(i + 2).min(nb)].iter().sum::<u32>();
            let Some(peak) = (0..nb).max_by_key(|&i| (win(i), std::cmp::Reverse(i))) else { break };
            let count = win(peak);
            if (count as f64) < 0.004 * total || count < 30 {
                break;
            }
            let centre = lo + (peak as f64 + 0.5) * w;
            let ids: Vec<u32> = members.iter().filter(|m| (m.0 - centre).abs() <= 1.5 * w).map(|m| m.1).collect();
            for i in peak.saturating_sub(2)..(peak + 3).min(nb) {
                h[i] = 0;
            }
            out.push((d, centre, ids.len() as f64 / total, ids));
        }
    }
    out.sort_by(|a, b| b.2.total_cmp(&a.2));
    out.truncate(max);
    out
}

/// Proposes a pose that puts the largest flat face on Z = 0 with the rest of the scan above it,
/// lines the walls up with X and Y, puts the longer side along X and centres the scan on the
/// origin in X and Y.
///
/// Method: 300 000 points are spread evenly over the surface. Their normals are binned to find
/// the directions most of the surface faces; along each, the offset where points pile up within
/// a 0.6 mm slab gives a flat face, and the largest one wins and is refined by a robust plane
/// fit. The turn about Z comes from the normals of the walls (faces within 15 degrees of
/// upright), folded four ways so that opposite and perpendicular walls all vote together.
///
/// Up is the more open side (the side with more empty space between the scan's extent and its
/// first surface, as for a tub) when that is clear, otherwise the side the surface's centre is
/// on. Both ways up are returned as alternatives with the evidence, and `question` words the
/// choice for the person. Which of the four turns about Z is "front" cannot be known.
pub fn propose_pose(index: &MeshIndex) -> Result<PoseProposal, String> {
    let set = points(index, None, 300_000);
    if set.len() < 100 {
        return Err("the scan has too little surface to propose a pose".into());
    }
    let pos = set.positions_f64();
    let nrm = set.normals_f64();
    let planes = dominant_planes(&pos, &nrm, 1, 0.6);
    let Some((dir, _, share, ids)) = planes.into_iter().next() else {
        return Err("no flat face was found; level the scan on points you pick instead".into());
    };
    let member: Vec<V3> = ids.iter().map(|&i| pos[i as usize]).collect();
    let fit = fit_plane(&member, None, &FitOptions::default()).map_err(|e| format!("the largest flat face could not be fitted: {e}"))?;
    let mut centre = [0.0; 3];
    for p in &pos {
        centre = add(centre, *p);
    }
    centre = scale(centre, 1.0 / pos.len() as f64);
    // Extents come from the surface samples with the outermost 0.1% set aside, so that stray
    // specks of scan do not count.
    let span = |d: V3| -> (f64, f64) {
        let mut v: Vec<f64> = pos.iter().map(|p| dot(*p, d)).collect();
        let k = v.len() / 1000;
        let n = v.len();
        let lo = *v.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1;
        let hi = *v.select_nth_unstable_by(n - 1 - k, |a, b| a.total_cmp(b)).1;
        (lo, hi)
    };
    // Which way is up. Two pieces of evidence:
    // (1) the open side: seen along the face's normal from each side, how much empty volume
    //     lies between the scan's outer extent and the first surface (a tub is deep from its
    //     open side and shallow from underneath);
    // (2) the bulk: which side of the face the surface's centre is on.
    let n0 = fit.normal;
    let (e1, e2) = basis(n0);
    let cell = 3.0 * (set.area / set.len() as f64).sqrt();
    let (hlo, hhi) = span(n0);
    let mut cols: std::collections::HashMap<(i64, i64), (f64, f64)> = std::collections::HashMap::new();
    for p in &pos {
        let h = dot(*p, n0).clamp(hlo, hhi);
        let c = cols.entry(((dot(*p, e1) / cell).floor() as i64, (dot(*p, e2) / cell).floor() as i64)).or_insert((h, h));
        c.0 = c.0.min(h);
        c.1 = c.1.max(h);
    }
    let (mut cav_plus, mut cav_minus) = (0.0, 0.0);
    for (lo, hi) in cols.values() {
        cav_plus += (hhi - hi) * cell * cell;
        cav_minus += (lo - hlo) * cell * cell;
    }
    let open_ratio = cav_plus.max(cav_minus) / cav_plus.min(cav_minus).max(1e-9 * cell * cell * cell);
    let open_side = if cav_plus >= cav_minus { n0 } else { scale(n0, -1.0) };
    let bulk_side = if dot(n0, centre) >= dot(n0, fit.centre) { n0 } else { scale(n0, -1.0) };
    let open_clear = open_ratio >= 1.5;
    let up = if open_clear { open_side } else { bulk_side };
    let agree = dot(open_side, bulk_side) > 0.0;

    // The turn about Z comes from the walls, folded four ways.
    let (mut c4, mut s4, mut walls) = (0.0, 0.0, 0usize);
    let (w1, w2) = basis(up);
    for n in &nrm {
        if dot(*n, up).abs() < 15f64.to_radians().sin() && *n != [0.0; 3] {
            let a = dot(*n, w2).atan2(dot(*n, w1));
            c4 += (4.0 * a).cos();
            s4 += (4.0 * a).sin();
            walls += 1;
        }
    }
    let alignment = if walls > 0 { (c4 * c4 + s4 * s4).sqrt() / walls as f64 } else { 0.0 };
    let wall_share = walls as f64 / pos.len() as f64;
    let mut notes = Vec::new();
    let mut phi = s4.atan2(c4) / 4.0;
    let by_walls = alignment >= 0.2 && wall_share >= 0.03;
    if !by_walls {
        // No straight walls: use the longest spread of the scan seen from above.
        let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
        for p in &pos {
            let e = sub(*p, centre);
            let (x, y) = (dot(e, w1), dot(e, w2));
            sxx += x * x;
            sxy += x * y;
            syy += y * y;
        }
        phi = 0.5 * (2.0 * sxy).atan2(sxx - syy);
        notes.push("the walls do not line up with two directions, so the turn about Z follows the scan's longest spread".to_string());
    }
    let mut ex = add(scale(w1, phi.cos()), scale(w2, phi.sin()));
    let mut ey = cross(up, ex);
    // Longer side along X.
    let (xr, yr) = (span(ex), span(ey));
    if yr.1 - yr.0 > xr.1 - xr.0 {
        let old = ex;
        ex = ey;
        ey = scale(old, -1.0);
    }
    let build = |ex: V3, ey: V3, ez: V3| {
        pose_from_axes(ex, ey, ez, |turn| {
            let (x, y) = (span(turn.m[0]), span(turn.m[1]));
            [-0.5 * (x.0 + x.1), -0.5 * (y.0 + y.1), -dot(turn.m[2], fit.centre)]
        })
    };
    let (rotate_deg, mv, rigid) = build(ex, ey, up);
    // The other way up: turned over about X, the same face still on Z = 0.
    let (frot, fmv, frigid) = build(ex, scale(ey, -1.0), scale(up, -1.0));
    let zspan = span(rigid.m[2]);
    let below = -(zspan.0 + mv[2]).min(0.0);
    let face_up = dot(dir, up) > 0.0;
    let plane_ok = share >= 0.05 && fit.q.rms < 0.5;
    let walls_ok = by_walls && alignment >= 0.5;
    let up_ok = open_ratio >= 2.0 && agree;
    let confidence = match (plane_ok, walls_ok, up_ok) {
        (true, true, true) => Confidence::High,
        (false, false, _) => Confidence::Low,
        _ => Confidence::Medium,
    };
    notes.insert(0, format!("the largest flat face ({:.0}% of the surface, flat within {} mm rms) is level at Z = 0; it faces {}", share * 100.0, num(fit.q.rms), if face_up { "up (an inside floor or a top)" } else { "down (an underside)" }));
    let up_evidence = format!(
        "open side: {} mm3 of empty space above the surface against {} mm3 below ({}x){}; the surface's centre is {} the level face",
        num((if dot(open_side, up) > 0.0 { cav_plus.max(cav_minus) } else { cav_plus.min(cav_minus) }).round()),
        num((if dot(open_side, up) > 0.0 { cav_plus.min(cav_minus) } else { cav_plus.max(cav_minus) }).round()),
        num((open_ratio.min(999.0) * 10.0).round() / 10.0),
        if open_clear { "" } else { ", too close to call" },
        if dot(bulk_side, up) > 0.0 { "above" } else { "below" }
    );
    notes.insert(1, format!("up was chosen as the more open side. {up_evidence}"));
    if below > 0.05 {
        notes.push(format!("the scan reaches {} mm below the level face; to stand it on its lowest point instead, add {} to the move's Z", num(below), num(below)));
    }
    if by_walls {
        notes.push(format!("{:.0}% of the surface is upright wall; its directions agree {:.0}% with a right-angled layout", wall_share * 100.0, alignment * 100.0));
    }
    notes.push("which way is front is not known: the scan may need a further 90, 180 or 270 degree turn about Z".to_string());
    let proposed = PoseAlternative { label: "open side up".to_string(), rotate_deg, mv, rigid, evidence: up_evidence };
    let flipped = PoseAlternative {
        label: "open side down".to_string(),
        rotate_deg: frot,
        mv: fmv,
        rigid: frigid,
        evidence: if up_ok { "the other way up; nothing in the scan speaks for it".to_string() } else { "the other way up; the evidence above does not rule it out".to_string() },
    };
    let question = format!("Is the more open side of the part up? If yes: {}. If it should be the other way up: rotate=[{}, {}, {}], move=[{}, {}, {}].", proposed.code(), num(frot[0]), num(frot[1]), num(frot[2]), num(fmv[0]), num(fmv[1]), num(fmv[2]));
    Ok(PoseProposal { rotate_deg, mv, rigid, plane_area: share * set.area, plane_share: share, plane_rms: fit.q.rms, wall_alignment: alignment, open_side_ratio: open_ratio, confidence, notes, alternatives: vec![proposed, flipped], question })
}

/// A pose that makes the plane through picked points level at Z = 0.
///
/// `above` is any point on the side that should end up above the plane (the scan's centre, for
/// a scan standing on the picked face). The turn is the smallest one that levels the plane, so
/// directions in X and Y change as little as possible; the plane's own centre moves to the
/// origin's height only (X and Y are kept).
pub fn level_on_points(picked: &[V3], above: V3) -> Result<PoseProposal, String> {
    let (n, d) = plane_through(picked).map_err(|e| e.to_string())?;
    let (mut up, mut off) = (n, d);
    if dot(up, above) < off {
        up = scale(up, -1.0);
        off = -off;
    }
    // Smallest rotation taking `up` to +Z: keep the horizontal direction that stays put.
    let z = [0.0, 0.0, 1.0];
    let axis = unit(cross(up, z));
    let (ex, ey) = if axis == [0.0; 3] {
        if up[2] > 0.0 {
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
        } else {
            ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0])
        }
    } else {
        let back = Rigid::rotation_about([0.0; 3], axis, -dot(up, z).clamp(-1.0, 1.0).acos());
        (back.apply_vec([1.0, 0.0, 0.0]), back.apply_vec([0.0, 1.0, 0.0]))
    };
    let on_plane = scale(up, off);
    let (rotate_deg, mv, rigid) = pose_from_axes(ex, ey, up, |turn| [0.0, 0.0, -dot(turn.m[2], on_plane)]);
    let mut worst = 0.0f64;
    for p in picked {
        worst = worst.max((dot(n, *p) - d).abs());
    }
    let rms = (picked.iter().map(|p| (dot(n, *p) - d).powi(2)).sum::<f64>() / picked.len() as f64).sqrt();
    let notes = vec![
        format!("levelled on {} picked points; the farthest lies {} mm off their plane", picked.len(), num(worst)),
        "X and Y directions are kept as close to the scan's own as levelling allows".to_string(),
    ];
    Ok(PoseProposal { rotate_deg, mv, rigid, plane_area: 0.0, plane_share: 0.0, plane_rms: rms, wall_alignment: 0.0, open_side_ratio: 0.0, confidence: if picked.len() >= 4 && worst < 0.5 { Confidence::High } else { Confidence::Medium }, notes, alternatives: Vec::new(), question: String::new() })
}

/// Levels a scan that already has a pose: `picked` are points in POSED coordinates on the face
/// that should lie in Z = 0 (three or more), `above` a posed point on the side that should be
/// up. Returns the corrected pose of the scan file itself (the old pose followed by the
/// smallest turn that levels the face), ready to replace the old `rotate=, move=`.
pub fn level_on(picked: &[V3], above: V3, pose: &Rigid) -> Result<PoseProposal, String> {
    let mut p = level_on_points(picked, above)?;
    let whole = p.rigid.after(pose);
    let correction = euler_deg(&p.rigid.m);
    p.notes.insert(0, format!("the pose given, then a correction of rotate=[{}, {}, {}], move=[{}, {}, {}] that levels the picked face at Z = 0", num(correction[0]), num(correction[1]), num(correction[2]), num(p.rigid.t[0]), num(p.rigid.t[1]), num(p.rigid.t[2])));
    p.rotate_deg = euler_deg(&whole.m);
    p.mv = whole.t;
    p.rigid = whole;
    p.alternatives.clear();
    p.question = String::new();
    Ok(p)
}

/// A posed scan levelled on one of its faces.
#[derive(Clone, Debug)]
pub struct Levelled {
    /// The corrected pose of the scan file: `rotate=` (degrees; X, then Y, then Z) and `move=`.
    pub rotate_deg: V3,
    pub mv: V3,
    pub rigid: Rigid,
    /// How far the face was from level, degrees, and the face found in the box (posed
    /// coordinates, before the correction).
    pub tilt_deg: f64,
    pub plane: crate::fit::PlaneFit,
    /// Bounding box of the scan in the corrected pose.
    pub bounds: (V3, V3),
}

/// Levels a scan that already has a pose on the flat face inside `region` (a box in POSED
/// coordinates): the scan is turned the least that makes the face horizontal, about the
/// face's centre, which stays where it is. The face keeps looking up or down as it did.
/// `index` is the scan in the file's own coordinates.
pub fn level_on_box(index: &MeshIndex, pose: &Rigid, region: &crate::query::Region, o: &crate::fit::FitOptions) -> Result<Levelled, String> {
    let posed = index.transformed(pose);
    let rough = crate::measure::plane_in(&posed, Some(region), o).map_err(|e| format!("no flat face in the box: {e}"))?;
    // A box around a floor holds both of its faces: keep the one with more surface.
    let set = points(&posed, Some(region), 100_000);
    let (pos, nrm) = (set.positions_f64(), set.normals_f64());
    let side = |up: bool| -> Vec<V3> { (0..pos.len()).filter(|&i| (dot(nrm[i], rough.normal) > 0.5) == up && dot(nrm[i], rough.normal).abs() > 0.5).map(|i| pos[i]).collect() };
    let (a, b) = (side(true), side(false));
    let one = if a.len() >= b.len() { a } else { b };
    let plane = fit_plane(&one, None, o).map_err(|e| format!("no flat face in the box: {e}"))?;
    let n = plane.normal;
    let target = [0.0, 0.0, if n[2] >= 0.0 { 1.0 } else { -1.0 }];
    let tilt = dot(n, target).clamp(-1.0, 1.0).acos();
    if tilt.to_degrees() > 45.0 {
        return Err(format!("the face in the box is {:.1} degrees from level: it is a wall, not a face to level on", tilt.to_degrees()));
    }
    let axis = unit(cross(n, target));
    let fix = if axis == [0.0; 3] { Rigid::IDENTITY } else { Rigid::rotation_about(plane.centre, axis, tilt) };
    let whole = fix.after(pose);
    let bounds = index.transformed(&whole).bounds().ok_or("the scan is empty")?;
    Ok(Levelled { rotate_deg: euler_deg(&whole.m), mv: whole.t, rigid: whole, tilt_deg: tilt.to_degrees(), plane, bounds })
}
