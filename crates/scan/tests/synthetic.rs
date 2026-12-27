mod common;
use common::*;
use reopenscad_analysis::{MeshIndex, Rigid};
use reopenscad_geom::testkit;
use reopenscad_geom::{boolean, Op};
use reopenscad_scan::linalg::Rng;
use reopenscad_scan::*;

fn fo() -> FitOptions {
    FitOptions::default()
}

fn close(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: got {a}, expected {b} within {tol}");
}

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("reopenscad-scan-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cube_tris() -> Vec<Tri> {
    let m = testkit::cuboid([0.0; 3], [10.0, 20.0, 30.0], 0);
    m.tris.iter().map(|t| [m.verts[t[0] as usize], m.verts[t[1] as usize], m.verts[t[2] as usize]]).collect()
}

#[test]
fn import_formats_agree_and_clean() {
    let tris = cube_tris();
    let (bin, rb) = import::read(&stl_bytes(&tris), "a.stl").unwrap();
    assert_eq!(rb.format, Format::StlBinary);
    assert_eq!((rb.triangles, rb.vertices, rb.components, rb.open_edges), (12, 8, 1, 0));
    close(rb.volume.unwrap(), 6000.0, 1e-9, "volume");
    close(rb.area, 2200.0, 1e-9, "area");
    assert_eq!(rb.bounds, ([0.0; 3], [10.0, 20.0, 30.0]));

    let mut ascii = String::from("solid cube\n");
    for t in &tris {
        ascii += " facet normal 0 0 0\n  outer loop\n";
        for p in t {
            ascii += &format!("   vertex {} {:e} {}\n", p[0], p[1], p[2]);
        }
        ascii += "  endloop\n endfacet\n";
    }
    ascii += "endsolid cube\n";
    let (asc, ra) = import::read(ascii.as_bytes(), "a.stl").unwrap();
    assert_eq!(ra.format, Format::StlAscii);
    assert_eq!(asc.tris.len(), 12);
    assert_eq!(ra.volume, rb.volume);

    let mut obj = String::from("# cube\n");
    for v in &bin.verts {
        obj += &format!("v {} {} {}\n", v[0], v[1], v[2]);
    }
    // One quad face and triangles with texture and normal indices, and a negative index.
    for t in &bin.tris {
        obj += &format!("f {}/1/1 {}//2 {}\n", t[0] + 1, t[1] + 1, t[2] as i64 - bin.verts.len() as i64);
    }
    let (_, ro) = import::read(obj.as_bytes(), "a.obj").unwrap();
    assert_eq!(ro.format, Format::Obj);
    assert_eq!((ro.triangles, ro.vertices, ro.open_edges), (12, 8, 0));
    assert_eq!(ro.volume, rb.volume);

    // A degenerate triangle, a broken number and a missing face.
    let mut bad = tris.clone();
    let gone = bad.pop().unwrap();
    bad.push([[1.0, 1.0, 1.0], [2.0, 2.0, 2.0], [3.0, 3.0, 3.0]]);
    bad.push([[1.0, 1.0, 1.0], [1.0, 1.0, 1.0], [5.0, 3.0, 3.0]]);
    bad.push([[f64::NAN, 1.0, 1.0], [2.0, 1.0, 1.0], [5.0, 3.0, 3.0]]);
    let (_, r) = import::read(&stl_bytes(&bad), "a.stl").unwrap();
    assert_eq!((r.source_triangles, r.triangles, r.dropped_degenerate, r.dropped_nonfinite), (14, 11, 2, 1));
    assert_eq!((r.open_edges, r.boundary_loop_count), (3, 1));
    assert!(r.volume.is_none());
    let len = |a: V3, b: V3| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    close(r.boundary_loops[0].length, len(gone[0], gone[1]) + len(gone[1], gone[2]) + len(gone[2], gone[0]), 1e-9, "hole edge length");
    assert!(r.boundary_loops[0].closed);

    assert!(matches!(import::read(b"PK\x03\x04rest of a zip", "a.3mf"), Err(ScanError::Format(_))));
    assert!(matches!(import::read(b"", "a.stl"), Err(_)));
}

#[test]
fn cache_round_trip_and_damage() {
    let dir = tmp("cache");
    let file = dir.join("part.stl");
    let mut tris = tub();
    tris.extend(post());
    std::fs::write(&file, stl_bytes(&tris)).unwrap();
    let before = std::fs::read(&file).unwrap();
    let cache = dir.join("cache");
    let a = open(&file, Some(&cache)).unwrap();
    assert_eq!(a.origin, Origin::Imported);
    assert!(a.cache_note.is_none());
    let b = open(&file, Some(&cache)).unwrap();
    assert_eq!(b.origin, Origin::Cache);
    assert_eq!(a.report, b.report);
    assert_eq!(a.index.verts(), b.index.verts());
    assert_eq!(a.index.tris(), b.index.tris());
    // Same answers from the loaded tree.
    let p = [3.0, 4.0, 50.0];
    assert_eq!(a.index.nearest(p), b.index.nearest(p));
    assert_eq!(section_z(&a.index, 20.0, None), section_z(&b.index, 20.0, None));

    // Damage: one flipped byte, then a cut-off file. Both are noticed and rebuilt.
    let cf = b.cache_file.clone().unwrap();
    let mut bytes = std::fs::read(&cf).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0x40;
    std::fs::write(&cf, &bytes).unwrap();
    let c = open(&file, Some(&cache)).unwrap();
    assert_eq!(c.origin, Origin::Imported);
    assert!(c.cache_note.as_ref().unwrap().contains("checksum"), "{:?}", c.cache_note);
    assert_eq!(open(&file, Some(&cache)).unwrap().origin, Origin::Cache);
    bytes.truncate(100);
    std::fs::write(&cf, &bytes).unwrap();
    assert_eq!(open(&file, Some(&cache)).unwrap().origin, Origin::Imported);

    // A changed source file gets its own entry; the source is never written.
    assert_eq!(std::fs::read(&file).unwrap(), before);
    tris.pop();
    std::fs::write(&file, stl_bytes(&tris)).unwrap();
    let d = open(&file, Some(&cache)).unwrap();
    assert_eq!(d.origin, Origin::Imported);
    assert_ne!(d.hash, a.hash);
    // The post's foot is an open ring of 64 edges; the removed triangle adds 3.
    assert_eq!(d.report.open_edges, 67);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clean_tub_is_closed() {
    let (_, r) = import::read(&stl_bytes(&tub()), "tub.stl").unwrap();
    assert_eq!((r.open_edges, r.non_manifold_edges, r.inconsistent_edges, r.components), (0, 0, 0, 1));
    assert!(r.volume.unwrap() > 0.0);
}

/// The composite of the scan's pose and the proposed one must be the identity, or a half turn
/// about Z, which nothing in the scan can decide.
fn assert_recovered(total: &Rigid, angle_tol_deg: f64, shift_tol: f64) {
    let m = total.m;
    let tilt = m[2][2].clamp(-1.0, 1.0).acos().to_degrees();
    assert!(tilt < angle_tol_deg, "tilt {tilt} deg");
    assert!(m[0][0].abs() > (angle_tol_deg.to_radians()).cos(), "turn about Z is off: {:?}", m);
    for k in 0..3 {
        assert!(total.t[k].abs() < shift_tol, "shift {:?}", total.t);
    }
}

#[test]
fn pose_proposal_recovers_the_pose() {
    for seed in [1, 2, 3, 4] {
        let s = synthetic(seed, 0.02);
        let p = propose_pose(&s.scan).unwrap();
        assert_eq!(p.confidence, Confidence::High, "{:?}", p.notes);
        assert_recovered(&p.rigid.after(&s.pose), 0.1, 0.15);
        // The printed line carries the same pose.
        let code = p.code();
        assert!(code.starts_with("rotate=[") && code.contains("], move=["), "{code}");
        assert_eq!(Rigid::move_rotate(p.mv, p.rotate_deg, [0.0; 3]), p.rigid);
        close(p.plane_area, SIZE[0] * SIZE[1] - (4.0 - std::f64::consts::PI) * R * R, 150.0, "floor area");
    }
}

#[test]
fn levelling_on_picked_points() {
    let s = synthetic(5, 0.02);
    // Four points picked on the underside, given in the scan's pose.
    let picks: Vec<V3> = [[-40.0, -20.0, 0.0], [40.0, -25.0, 0.0], [35.0, 22.0, 0.0], [-30.0, 25.0, 0.0]].iter().map(|p| s.pose.apply(*p)).collect();
    let above = s.pose.apply([0.0, 0.0, 20.0]);
    let p = level_on_points(&picks, above).unwrap();
    let total = p.rigid.after(&s.pose);
    assert!(total.m[2][2] > (0.01f64.to_radians()).cos(), "{:?}", total.m);
    close(total.apply([10.0, 5.0, 0.0])[2], 0.0, 2e-3, "picked plane at z=0");
    close(total.apply([10.0, 5.0, 7.0])[2], 7.0, 2e-3, "up is up");
    assert!(level_on_points(&picks[..2], above).is_err());
    assert!(level_on_points(&[[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]], above).is_err());
}

fn truth(z: f64) -> ([f64; 2], f64) {
    ([SIZE[0] + 2.0 * grow(z), SIZE[1] + 2.0 * grow(z)], R + grow(z))
}

#[test]
fn rrect_fits_recover_size_radius_draft_and_wall() {
    let s = synthetic(6, 0.02);
    let mut sizes = Vec::new();
    for z in [5.0, 20.0, 35.0] {
        let cut = section_z(&s.canonical, z, None);
        let outer = fit_rrect(&cut.sample_2d_facing(0.25, true), &fo()).unwrap();
        let (size, r) = truth(z);
        close(outer.size[0], size[0], 0.03, "outer length");
        close(outer.size[1], size[1], 0.03, "outer width");
        close(outer.r, r, 0.06, "outer corner radius");
        close(outer.centre[0], 0.0, 0.02, "centre x");
        close(outer.centre[1], 0.0, 0.02, "centre y");
        close(outer.rotation_deg, 0.0, 0.02, "rotation");
        assert!(outer.q.rms < 0.03, "rms {}", outer.q.rms);
        assert_eq!(outer.corners_seen, 4);
        // The window in the wall shows as missing outline, and only where it is.
        if z < CUT.0[2] {
            assert!(outer.q.coverage > 0.99, "coverage {}", outer.q.coverage);
        } else {
            assert!(outer.q.coverage > 0.88 && outer.q.coverage < 0.95, "coverage {}", outer.q.coverage);
        }
        // Wall thickness from the inside outline (the post and the rib are in there too).
        let inner = fit_rrect(&cut.sample_2d_facing(0.25, false), &FitOptions { min_inlier_fraction: 0.3, ..fo() }).unwrap();
        close(0.5 * (outer.size[0] - inner.size[0]), WALL, 0.03, "wall from length");
        close(0.5 * (outer.size[1] - inner.size[1]), WALL, 0.03, "wall from width");
        sizes.push((z, outer.size));
    }
    let draft = ((sizes[2].1[0] - sizes[0].1[0]) / (2.0 * (sizes[2].0 - sizes[0].0))).atan().to_degrees();
    close(draft, DRAFT_DEG, 0.05, "draft from sections");
}

#[test]
fn rrect_in_any_pose_and_typed_failures() {
    let mut rng = Rng(9);
    // A plain rotated rounded rectangle with a quarter of the points replaced by rubbish.
    let (c, s) = (0.5f64.cos(), 0.5f64.sin());
    let mut pts: Vec<[f64; 2]> = outline(30.0, 12.0, 5.0).iter().map(|p| [7.0 + p[0] * c - p[1] * s + 0.01 * rng.gauss(), -3.0 + p[0] * s + p[1] * c + 0.01 * rng.gauss()]).collect();
    for k in 0..pts.len() / 4 {
        pts[k * 4] = [rng.f() * 80.0 - 40.0, rng.f() * 80.0 - 40.0];
    }
    let f = fit_rrect(&pts, &fo()).unwrap();
    close(f.size[0], 60.0, 0.03, "length");
    close(f.size[1], 24.0, 0.03, "width");
    close(f.r, 5.0, 0.05, "radius");
    close(f.rotation_deg, 0.5f64.to_degrees(), 0.05, "rotation");
    close(f.centre[0], 7.0, 0.02, "cx");
    assert!(f.q.inliers < f.q.used && f.q.inliers as f64 > 0.7 * f.q.used as f64);

    // Only one straight side: nothing measures the rest.
    let side: Vec<[f64; 2]> = (0..200).map(|k| [k as f64 * 0.1, 0.001 * rng.gauss()]).collect();
    assert!(fit_rrect(&side, &fo()).is_err());
    assert!(matches!(fit_rrect(&side[..3], &fo()), Err(FitError::TooFewPoints { .. })));
    // Pure rubbish.
    let noise: Vec<[f64; 2]> = (0..500).map(|_| [rng.f() * 50.0, rng.f() * 50.0]).collect();
    assert!(matches!(fit_rrect(&noise, &fo()), Err(FitError::Scattered { .. })), "{:?}", fit_rrect(&noise, &fo()));
    assert!(matches!(fit_circle(&noise, &fo()), Err(FitError::Scattered { .. }) | Err(FitError::LowInliers { .. })), "{:?}", fit_circle(&noise, &fo()));
}

#[test]
fn circle_cylinder_and_cone() {
    let s = synthetic(7, 0.02);
    let (x, y, d, h) = POST;
    // Circle from a section inside a box around the post.
    let near = Region::xy([x - 8.0, y - 8.0], [x + 8.0, y + 8.0]);
    let cut = section_z(&s.canonical, FLOOR + 6.0, Some(&near));
    let c = fit_circle(&cut.sample_2d(0.1), &fo()).unwrap();
    close(c.d, d, 0.03, "post diameter");
    close(c.centre[0], x, 0.02, "post x");
    close(c.centre[1], y, 0.02, "post y");
    close(c.arc_sweep_deg, 360.0, 1e-9, "full circle");
    assert!(c.q.coverage > 0.99 && c.q.rms < 0.03);

    // Cylinder from surface points in a box, in the scan's own (random) pose.
    let b = Region::new([x - 6.0, y - 6.0, FLOOR + 1.0], [x + 6.0, y + 6.0, FLOOR + h - 1.0]);
    let pts = points(&s.canonical, Some(&b), 20_000);
    let posed: Vec<V3> = pts.positions_f64().iter().map(|p| s.pose.apply(*p)).collect();
    let nposed: Vec<V3> = pts.normals_f64().iter().map(|n| s.pose.apply_vec(*n)).collect();
    for normals in [Some(&nposed[..]), None] {
        let f = fit_cylinder(&posed, normals, None, false, &fo()).unwrap();
        close(f.d, d, 0.03, "cylinder diameter");
        let axis = s.pose.apply_vec([0.0, 0.0, 1.0]);
        let cosang = (f.axis[0] * axis[0] + f.axis[1] * axis[1] + f.axis[2] * axis[2]).abs();
        assert!(cosang > (0.1f64.to_radians()).cos(), "axis off by {} deg", cosang.acos().to_degrees());
        close(f.length, h - 2.0, 0.3, "length along the axis");
        let on_axis = s.pose.apply([x, y, FLOOR + 0.5 * h]);
        let off = ((f.point[0] - on_axis[0]).powi(2) + (f.point[1] - on_axis[1]).powi(2) + (f.point[2] - on_axis[2]).powi(2)).sqrt();
        assert!(off < 0.2, "axis point off by {off}");
        assert_eq!(f.draft_deg, 0.0);
    }

    // A cone: d 20 at the bottom, 24 at 30 mm, with noise and 10% rubbish.
    let mut rng = Rng(11);
    let mut cone = Vec::new();
    for _ in 0..6000 {
        let (a, t) = (rng.f() * std::f64::consts::TAU, rng.f() * 30.0);
        let r = 10.0 + 2.0 * t / 30.0 + 0.02 * rng.gauss();
        cone.push(s.pose.apply([r * a.cos(), r * a.sin(), t]));
    }
    for k in 0..600 {
        cone[k * 10] = s.pose.apply([rng.f() * 40.0 - 20.0, rng.f() * 40.0 - 20.0, rng.f() * 30.0]);
    }
    let f = fit_cylinder(&cone, None, None, true, &fo()).unwrap();
    close(f.draft_deg.abs(), (2.0f64 / 30.0).atan().to_degrees(), 0.05, "cone half-angle");
    close(f.d, 22.0, 0.05, "diameter at the middle");
    let (lo, hi) = (f.d_ends[0].min(f.d_ends[1]), f.d_ends[0].max(f.d_ends[1]));
    close(lo, 20.0, 0.1, "small end");
    close(hi, 24.0, 0.1, "large end");
    // The same points are not a straight cylinder: refused, not returned as a poor success.
    assert!(matches!(fit_cylinder(&cone, None, None, false, &fo()), Err(FitError::Scattered { .. })));

    // Typed failures.
    assert!(matches!(fit_circle(&[[0.0, 0.0], [1.0, 0.0]], &fo()), Err(FitError::TooFewPoints { .. })));
    let line: Vec<[f64; 2]> = (0..100).map(|k| [k as f64, 2.0 * k as f64]).collect();
    assert!(fit_circle(&line, &fo()).is_err());
    let arc: Vec<[f64; 2]> = (0..200).map(|k| (k as f64 * 0.1).to_radians()).map(|a| [50.0 * a.cos(), 50.0 * a.sin()]).collect();
    assert!(matches!(fit_circle(&arc, &fo()), Err(FitError::LowCoverage { .. })));
    let half: Vec<[f64; 2]> = (0..180).map(|k| (k as f64).to_radians()).map(|a| [3.0 + 50.0 * a.cos(), 50.0 * a.sin()]).collect();
    let hf = fit_circle(&half, &fo()).unwrap();
    close(hf.r, 50.0, 1e-6, "half circle radius");
    close(hf.q.coverage, 0.5, 0.02, "half circle coverage");
    close(hf.arc_sweep_deg, 180.0, 5.0, "arc sweep");
}

#[test]
fn plane_line_poly_patch() {
    let mut rng = Rng(21);
    let s = synthetic(8, 0.02);
    // The floor, from points in a box, with the post and rib standing in it as outliers.
    let b = Region::new([-50.0, -30.0, FLOOR - 0.5], [50.0, 30.0, FLOOR + 4.0]);
    let pts = points(&s.canonical, Some(&b), 30_000).positions_f64();
    let f = fit_plane(&pts, Some([0.0, 0.0, 100.0]), &fo()).unwrap();
    close(f.offset, FLOOR, 0.005, "floor height");
    assert!(f.normal[2] > (0.02f64.to_radians()).cos(), "{:?}", f.normal);
    assert!(f.q.rms < 0.03 && f.q.inliers < f.q.used);
    close(f.size[0], 100.0, 1.0, "long side of the patch");
    assert!(matches!(fit_plane(&pts[..2], None, &fo()), Err(FitError::TooFewPoints { .. })));
    let on_line: Vec<V3> = (0..50).map(|k| [k as f64, 2.0 * k as f64, 0.5 * k as f64]).collect();
    assert!(matches!(fit_plane(&on_line, None, &fo()), Err(FitError::Degenerate(_))));

    // A line with a fifth of the points far off.
    let dir = [0.6, 0.0, 0.8];
    let mut lp: Vec<V3> = (0..500).map(|k| k as f64 * 0.1).map(|t| [1.0 + dir[0] * t + 0.01 * rng.gauss(), 2.0 + 0.01 * rng.gauss(), 3.0 + dir[2] * t + 0.01 * rng.gauss()]).collect();
    for k in 0..100 {
        lp[k * 5] = [rng.f() * 30.0, rng.f() * 30.0, rng.f() * 30.0];
    }
    let l = fit_line(&lp, &fo()).unwrap();
    assert!((l.dir[0] * dir[0] + l.dir[2] * dir[2]).abs() > 1.0 - 1e-6, "{:?}", l.dir);
    close(l.length, 49.9, 0.2, "line length");
    assert!(l.q.rms < 0.03 && l.q.coverage > 0.95);

    // A cubic with outliers.
    let truth = [2.0, -0.5, 0.03, 0.001];
    let mut pp: Vec<[f64; 2]> = (0..400).map(|k| -20.0 + k as f64 * 0.1).map(|x| [x, truth[0] + truth[1] * x + truth[2] * x * x + truth[3] * x * x * x + 0.01 * rng.gauss()]).collect();
    for k in 0..60 {
        pp[k * 6][1] += 5.0 + rng.f() * 10.0;
    }
    let p = fit_poly(&pp, 3, &fo()).unwrap();
    for k in 0..4 {
        close(p.coeffs[k], truth[k], 0.01 * (0.05f64).powi(k as i32).max(1e-3), "coefficient");
    }
    close(p.eval(10.0), truth[0] + truth[1] * 10.0 + truth[2] * 100.0 + truth[3] * 1000.0, 0.01, "value");
    assert!(p.q.rms < 0.02);
    assert!(matches!(fit_poly(&pp[..3], 3, &fo()), Err(FitError::TooFewPoints { .. })));

    // A smooth dome as a patch; then the same with a hole in the data.
    let dome = |x: f64, y: f64| 10.0 - 0.01 * x * x - 0.02 * y * y;
    let mut dp: Vec<V3> = (0..60_000).map(|_| {
        let (x, y) = (rng.f() * 44.0 - 22.0, rng.f() * 34.0 - 17.0);
        [x, y, dome(x, y) + 0.02 * rng.gauss()]
    })
    .collect();
    for k in 0..3000 {
        dp[k * 20][2] += 3.0 + rng.f() * 5.0;
    }
    let g = fit_patch(&dp, [-20.0, -15.0], [20.0, 15.0], 21, 16, &fo()).unwrap();
    assert_eq!((g.grid.len(), g.grid[0].len()), (16, 21));
    let mut worst = 0.0f64;
    for row in &g.grid {
        for q in row {
            worst = worst.max((q[2] - dome(q[0], q[1])).abs());
        }
    }
    assert!(worst < 0.03, "patch is off by {worst}");
    close(g.grid[0][0][0], -20.0, 1e-12, "grid corner");
    close(g.grid[15][20][1], 15.0, 1e-12, "grid corner");
    assert!(g.q.rms < 0.04 && g.q.coverage == 1.0);
    let holed: Vec<V3> = dp.iter().copied().filter(|p| (p[0] - 5.0).abs() > 4.0 || (p[1] - 2.0).abs() > 4.0).collect();
    match fit_patch(&holed, [-20.0, -15.0], [20.0, 15.0], 21, 16, &fo()) {
        Err(FitError::LowCoverage { coverage, .. }) => assert!(coverage > 0.9 && coverage < 0.99, "{coverage}"),
        other => panic!("a patch over a hole must fail: {other:?}"),
    }
}

#[test]
fn raw_queries() {
    // Clean tub: two closed outlines at mid height, counter-clockwise around material.
    let clean = index(&tub());
    let cut = section_z(&clean, 20.0, None);
    assert_eq!((cut.outlines.len(), cut.closed_count()), (2, 2));
    let area2 = |o: &Outline| -> f64 { (0..o.points.len()).map(|i| (o.points[i], o.points[(i + 1) % o.points.len()])).map(|(a, b)| a[0] * b[1] - a[1] * b[0]).sum::<f64>() };
    assert!(area2(&cut.outlines[0]) > 0.0 && area2(&cut.outlines[1]) < 0.0);
    let (size, r) = truth(20.0);
    close(cut.outlines[0].length, 2.0 * (size[0] + size[1]) - 8.0 * r + std::f64::consts::TAU * r, 0.05, "outline length");
    // Outward directions: every outer sample faces away from the centre.
    let (p, n) = cut.sample_2d_with_normals(1.0);
    let facing_out = p.iter().zip(&n).filter(|(p, n)| p[0] * n[0] + p[1] * n[1] > 0.0).count();
    assert!(facing_out > p.len() / 2 && facing_out < p.len());
    assert_eq!(cut.sample_2d_facing(1.0, true).len(), facing_out);

    // A tilted plane gives the same outline as a level cut of the tilted mesh.
    let tilt = Rigid::move_rotate([3.0, -2.0, 1.0], [20.0, -35.0, 50.0], [0.0; 3]);
    let tilted = clean.transformed(&tilt);
    let t = section(&tilted, tilt.apply([0.0, 0.0, 20.0]), tilt.apply_vec([0.0, 0.0, 1.0]), None);
    assert_eq!(t.closed_count(), 2);
    close(t.total_length(), cut.total_length(), 1e-3, "tilted section length");

    // The cut-away wall gives open outlines that stop at the window; nothing bridges it.
    let s = synthetic(12, 0.0);
    let c = section_z(&s.canonical, 25.0, None);
    let open: Vec<&Outline> = c.outlines.iter().filter(|o| !o.closed).collect();
    assert!(open.len() >= 2, "{} open outlines", open.len());
    for o in &open {
        for end in [o.points[0], *o.points.last().unwrap()] {
            let stray = !(end[0].abs() < 100.0 && end[1].abs() < 60.0) || end[2] != 25.0;
            assert!(stray || (end[0].abs() - 15.0).abs() < 1.5, "an outline ends at {end:?}");
        }
    }
    assert!(c.total_length() < cut.total_length() + 200.0);

    // in= cuts outlines at the box.
    let b = Region::xy([0.0, -100.0], [100.0, 0.0]);
    let q = section_z(&clean, 20.0, Some(&b));
    assert_eq!((q.outlines.len(), q.closed_count()), (2, 0));
    for o in &q.outlines {
        for p in &o.points {
            assert!(p[0] >= -1e-9 && p[1] <= 1e-9, "{p:?}");
        }
    }
    close(q.total_length(), 0.25 * cut.total_length(), 0.05, "a quarter of the outlines");
    let whole = section_z(&clean, 20.0, Some(&Region::new([-100.0; 3], [100.0; 3])));
    assert_eq!(whole.closed_count(), 2);
    close(whole.total_length(), cut.total_length(), 1e-9, "a box around everything changes nothing");

    // Rays: every crossing, with direction and side.
    let hits = ray(&clean, [-200.0, 0.0, 20.0], [1.0, 0.0, 0.0], None);
    assert_eq!(hits.len(), 4);
    assert!(hits[0].entering && !hits[1].entering && hits[2].entering && !hits[3].entering);
    close(hits[3].point[0] - hits[0].point[0], size[0], 1e-5, "width through the ray");
    close(hits[1].point[0] - hits[0].point[0], WALL, 1e-5, "wall through the ray");
    assert!(hits[0].normal[0] < -0.99);
    let right = ray(&clean, [-200.0, 0.0, 20.0], [1.0, 0.0, 0.0], Some(&Region::xy([0.0, -5.0], [100.0, 5.0])));
    assert_eq!(right.len(), 2);

    // Points: even over the surface, with normals, the same every time.
    let all = points(&clean, None, 50_000);
    assert_eq!(all.len(), 50_000);
    assert_eq!(all, points(&clean, None, 50_000));
    let floor_pts = all.positions.iter().zip(&all.normals).filter(|(p, n)| p[2] == 0.0 && n[2] == -1.0).count() as f64;
    let floor_area = SIZE[0] * SIZE[1] - (4.0 - std::f64::consts::PI) * R * R;
    close(floor_pts / 50_000.0, floor_area / all.area, 0.004, "share of points on the underside");
    let boxed = points(&clean, Some(&Region::new([0.0, 0.0, -1.0], [20.0, 20.0, 1.0])), 4000);
    assert!(boxed.len() > 1000 && boxed.positions.iter().all(|p| p[0] >= 0.0 && p[0] <= 20.0 && p[1] >= 0.0 && p[1] <= 20.0 && p[2] == 0.0));

    // Heights: top-down, holes marked missing.
    let h = heights(&s.canonical, Some(1.0), Some(&Region::new([-58.0, -38.0, -5.0], [58.0, 38.0, 100.0]))).unwrap();
    assert_eq!((h.nx, h.ny), (116, 76));
    let at = |x: f64, y: f64| h.get(((x - h.x0) / h.step).round() as usize, ((y - h.y0) / h.step).round() as usize);
    close(at(0.5, -20.5).unwrap(), FLOOR, 1e-6, "floor from above");
    close(at(POST.0 + 0.5, POST.1 + 0.5).unwrap(), FLOOR + POST.3, 1e-6, "post top");
    close(at(-20.5, -4.5).unwrap(), FLOOR + RIB.2, 1e-6, "rib top");
    // Only the four cells outside the rounded corners have nothing under them.
    assert_eq!(h.missing, 4);
    assert!(h.get(0, 0).is_none() && h.get(115, 75).is_none() && h.get(1, 1).is_some());
    // Looking only below the floor's underside there is nothing but the underside itself;
    // under the window, looking at the wall's height band, there is nothing at all.
    let band = heights(&s.canonical, Some(1.0), Some(&Region::new([-10.0, 39.0, 12.0], [10.0, 44.0, 100.0]))).unwrap();
    assert_eq!(band.missing, band.nx * band.ny);
    assert!(band.z.iter().all(|z| z.is_nan()));
    let beside = heights(&s.canonical, Some(1.0), Some(&Region::new([20.0, 39.0, 12.0], [40.0, 44.0, 100.0]))).unwrap();
    assert!(beside.missing < beside.nx * beside.ny && beside.coverage() > 0.3);
    assert!(heights(&clean, Some(-1.0), None).is_err());
    assert!(heights(&clean, None, Some(&Region::new([500.0; 3], [600.0; 3]))).is_err());
}

#[test]
fn features_list_floor_post_and_holes() {
    let s = synthetic(13, 0.02);
    let f = features(&s.canonical, &FeatureOptions { max_planes: 40, ..FeatureOptions::default() }).unwrap();
    // Largest flat face: the underside.
    let p = &f.planes[0];
    assert!(p.normal[2] < -0.9999, "{:?}", p.normal);
    close(p.offset, 0.0, 0.01, "underside level");
    close(p.area, SIZE[0] * SIZE[1] - (4.0 - std::f64::consts::PI) * R * R, 150.0, "underside area");
    // The inside floor and the rim are there too.
    assert!(f.planes.iter().any(|p| p.normal[2] > 0.9999 && (p.offset - FLOOR).abs() < 0.01), "inside floor missing");
    assert!(f.planes.iter().any(|p| p.normal[2] > 0.9999 && (p.offset - H).abs() < 0.02), "rim missing");
    // The rib's long sides (its 60 mm2 top is under the size that is listed).
    assert!(f.planes.iter().any(|p| p.normal[1] > 0.9999 && (p.offset - RIB.1[1]).abs() < 0.02 && (p.area - 300.0).abs() < 30.0), "rib side missing");
    assert!(f.planes.iter().any(|p| p.normal[1] < -0.9999 && (p.offset + RIB.0[1]).abs() < 0.02), "rib side missing");
    // The post, as a full outside cylinder.
    let post = f.cylinders.iter().find(|c| !c.hole && c.arc_deg > 300.0).expect("post not found");
    close(post.d, POST.2, 0.05, "post diameter");
    close(post.depth, POST.3, 1.0, "post height");
    assert!(post.axis[2].abs() > 0.9999);
    close(0.5 * (post.ends[0][0] + post.ends[1][0]), POST.0, 0.05, "post x");
    // Principal axes: the long side first.
    assert!(f.axes.axes[0][0].abs() > 0.99, "{:?}", f.axes);
    close(f.axes.extent[0], SIZE[0] + 2.0 * grow(H), 61.0, "extent along the long side");
    let code = f.code();
    assert!(code.contains("plane_1 = frame(") && code.contains("post_1 = cylinder(from=") && code.contains("axes = frame("), "{code}");

    // A block with two drilled holes: both found as holes with their diameters and depth.
    let block = testkit::cuboid([0.0; 3], [60.0, 40.0, 12.0], 0);
    let drill = |x: f64, y: f64, r: f64| testkit::translate(&testkit::prism(96, r, 20.0, 1), [x, y, -4.0]);
    let m = boolean(&boolean(&block, &drill(15.0, 20.0, 4.0), Op::Difference).unwrap(), &drill(42.0, 22.0, 6.5), Op::Difference).unwrap();
    let f = features(&MeshIndex::new(&m), &FeatureOptions { samples: 100_000, ..FeatureOptions::default() }).unwrap();
    let holes: Vec<&CylinderFeature> = f.cylinders.iter().filter(|c| c.hole).collect();
    assert_eq!(holes.len(), 2, "{:?}", f.cylinders);
    // A 96-sided prism of circumradius r: the fitted diameter lies between flats and corners.
    close(holes[0].d, 13.0, 0.03, "large hole");
    close(holes[1].d, 8.0, 0.03, "small hole");
    close(holes[0].depth, 12.0, 0.3, "hole depth");
    close(holes[1].ends[0][0], 15.0, 0.03, "hole x");
    close(f.planes[0].area, 60.0 * 40.0 - std::f64::consts::PI * (16.0 + 42.25), 40.0, "drilled face area");
    assert_eq!(f.planes.len(), 6);

    // The text report: answer first, lists say what was left out.
    let (_, rep) = import::read(&stl_bytes(&tub()[..2000]), "piece.stl").unwrap();
    let pose = propose_pose(&s.scan).unwrap();
    let text = report_text("piece.stl", &rep, Some(&pose), Some((&f, false)));
    assert!(text.starts_with("piece.stl: "), "{text}");
    assert!(text.contains("open: ") && text.contains("rotate=[") && text.contains("hole_1 = cylinder("), "{text}");
}

#[test]
fn deviation_finds_the_missing_rib_and_the_uncovered_wall() {
    let s = synthetic(14, 0.02);
    // The model: the tub and the post, but no rib.
    let mut m = tub();
    m.extend(post());
    let model = index(&tub());
    let d = deviation(&[&model], &s.canonical, &DeviationOptions { scan_samples: 150_000, model_samples: 60_000, ..DeviationOptions::default() }).unwrap();
    // The 95th percentile hides the rib and the post...
    assert!(d.value < 0.5, "p95 {}", d.value);
    assert!(d.median < 0.03);
    // ...the worst region does not: the post (15 high) and then the rib (10 high) stand out.
    let worst = &d.regions[0];
    close(worst.signed_max, POST.3, 0.2, "post height above the model's floor");
    close(worst.at[0], POST.0, 5.5, "post place");
    let rib = d.regions.iter().find(|r| r.at[0] > RIB.0[0] - 1.0 && r.at[0] < RIB.1[0] + 1.0 && (r.at[1] + 5.0).abs() < 2.0).expect("rib not listed");
    close(rib.signed_max, RIB.2, 0.2, "rib height");
    close(rib.area, 2.0 * 30.0 * 10.0 + 30.0 * 2.0 + 2.0 * 2.0 * 10.0, 120.0, "rib area");
    assert!(rib.bounds.1[0] - rib.bounds.0[0] > 28.0);
    // The single largest deviation is a stray speck far from everything; no region is made of it.
    assert!(d.max.0 > 20.0);

    // With the post in the model, the rib is the worst place.
    let model = index(&m);
    let d = deviation(&[&model], &s.canonical, &DeviationOptions { scan_samples: 150_000, model_samples: 60_000, ..DeviationOptions::default() }).unwrap();
    let worst = &d.regions[0];
    close(worst.signed_max, RIB.2, 0.2, "rib height");
    assert!(worst.at[0] > RIB.0[0] - 1.0 && worst.at[0] < RIB.1[0] + 1.0 && (worst.at[1] + 5.0).abs() < 2.0, "{:?}", worst.at);
    // The window in the wall is model surface without scan: outside and inside faces and rim.
    let window = 2.0 * 30.0 * 30.0 + 30.0 * WALL;
    assert!(d.uncovered_area > 0.6 * window && d.uncovered_area < 1.05 * window, "uncovered {} of {}", d.uncovered_area, window);
    let u = &d.uncovered[0];
    assert!(u.at[0].abs() < 3.0 && u.at[1] > 35.0 && u.at[2] > 15.0, "{:?}", u.at);
    // The cover distance comes from the scan alone (its triangles are about 1 mm).
    assert!(d.cover_distance >= 1.0 && d.cover_distance < 12.0, "{}", d.cover_distance);
    let text = d.text();
    assert!(text.starts_with("deviation p95 = "), "{text}");
    assert!(text.contains("worst places") && text.contains("the model not covered by the scan"), "{text}");

    // in= a box around the rib only: nothing else is compared, and nothing is uncovered.
    let near = Region::new([-40.0, -12.0, 0.0], [0.0, 2.0, 20.0]);
    let b = deviation(&[&model], &s.canonical, &DeviationOptions { within: Some(near), scan_samples: 20_000, model_samples: 5000, ..DeviationOptions::default() }).unwrap();
    close(b.max.0, RIB.2, 0.2, "rib in the box");
    assert!(b.value > 3.0, "inside the box the percentile shows the rib: {}", b.value);
    assert_eq!(b.uncovered_area, 0.0);

    // Signs: a scan that lies inside the model reads negative.
    let big = index(&cube_tris());
    let small_mesh = testkit::cuboid([1.0, 1.0, 1.0], [9.0, 19.0, 29.0], 0);
    let small = MeshIndex::new(&small_mesh);
    let n = deviation(&[&big], &small, &DeviationOptions { scan_samples: 5000, model_samples: 2000, ..DeviationOptions::default() }).unwrap();
    close(n.max.0, -1.0, 1e-6, "inside reads negative");
    close(n.min.0, -1.0, 1e-6, "one millimetre everywhere");
    let p = deviation(&[&small], &big, &DeviationOptions { scan_samples: 5000, model_samples: 2000, ..DeviationOptions::default() }).unwrap();
    assert!(p.min.0 >= 1.0 - 1e-6 && p.max.0 <= 3f64.sqrt() + 1e-6);
    assert!(deviation(&[&big], &small, &DeviationOptions { p: 120.0, ..DeviationOptions::default() }).is_err());
}

#[test]
fn fits_straight_from_a_mesh() {
    let s = synthetic(15, 0.02);
    let (x, y, d, h) = POST;
    let near = Region::new([x - 7.0, y - 7.0, FLOOR + 1.0], [x + 7.0, y + 7.0, FLOOR + h - 1.0]);
    close(circle_at(&s.canonical, FLOOR + 5.0, Some(&near), &fo()).unwrap().d, d, 0.03, "circle_at");
    close(cylinder_in(&s.canonical, Some(&near), false, &fo()).unwrap().d, d, 0.03, "cylinder_in");
    let (size, r) = truth(20.0);
    let f = rrect_at(&s.canonical, 20.0, None, Side::Outer, &fo()).unwrap();
    close(f.size[0], size[0], 0.03, "rrect_at length");
    close(f.r, r, 0.06, "rrect_at radius");
    // The underside from below: the normal points down, the way the surface faces.
    let under = plane_in(&s.canonical, Some(&Region::new([-50.0, -30.0, -1.0], [50.0, 30.0, 1.0])), &fo()).unwrap();
    assert!(under.normal[2] < -0.99999, "{:?}", under.normal);
    close(under.offset, 0.0, 0.005, "underside");
    // The straight part of the +x wall at z = 20, as a line and as a polynomial of degree 1.
    let wall = Region::new([55.0, -20.0, 0.0], [70.0, 20.0, 40.0]);
    let l = line_at(&s.canonical, 20.0, Some(&Region::new([59.5, -20.0, 0.0], [70.0, 20.0, 40.0])), &fo()).unwrap();
    assert!(l.dir[1].abs() > 0.999999 && l.point[2] == 20.0, "{l:?}");
    close(l.point[0], 0.5 * size[0], 0.01, "wall x");
    close(l.length, 40.0, 0.3, "line length");
    assert!(poly_at(&s.canonical, 20.0, Some(&wall), 1, &fo()).is_err(), "x does not vary along this wall");
    let front = poly_at(&s.canonical, 20.0, Some(&Region::new([-30.0, -50.0, 0.0], [30.0, -39.5, 40.0])), 1, &fo()).unwrap();
    close(front.coeffs[0], -0.5 * size[1], 0.01, "front wall y");
    close(front.coeffs[1], 0.0, 1e-3, "front wall slope");
    // A patch of the inside floor, away from post and rib; and one over the wall window fails.
    let g = patch_in(&s.canonical, Some(&Region::new([-50.0, 5.0, 2.0], [10.0, 30.0, 4.0])), 13, 6, &fo()).unwrap();
    assert!(g.grid.iter().flatten().all(|p| (p[2] - FLOOR).abs() < 0.02));
    assert!(matches!(circle_at(&s.canonical, 200.0, None, &fo()), Err(FitError::TooFewPoints { have: 0, .. })));
}

#[test]
fn one_corner_is_fitted_where_the_rectangle_is_not_whole() {
    let mut rng = Rng(21);
    // The +x+y quarter of a 60 x 24 rounded rectangle with r = 5, turned and moved.
    let (c, s) = (0.3f64.cos(), 0.3f64.sin());
    let place = |p: [f64; 2], rng: &mut Rng| [7.0 + p[0] * c - p[1] * s + 0.01 * rng.gauss(), -3.0 + p[0] * s + p[1] * c + 0.01 * rng.gauss()];
    let quarter: Vec<[f64; 2]> = outline(30.0, 12.0, 5.0).into_iter().filter(|p| p[0] > 14.0 && p[1] > 2.0).collect();
    let pts: Vec<[f64; 2]> = quarter.iter().map(|p| place(*p, &mut rng)).collect();
    assert!(fit_rrect(&pts, &fo()).is_err(), "a quarter is not a rounded rectangle");
    let f = fit_corner(&pts, &fo()).unwrap();
    close(f.r, 5.0, 0.05, "corner radius");
    let centre = place([25.0, 7.0], &mut Rng(0));
    assert!((f.centre[0] - centre[0]).abs() < 0.08 && (f.centre[1] - centre[1]).abs() < 0.08, "{:?} vs {:?}", f.centre, centre);
    close(f.angle_deg, 90.0, 0.2, "angle between the sides");
    assert!(f.q.rms < 0.03 && f.q.coverage > 0.8, "{}", f.summary());
    // each side points away from the apex along the rectangle's own axes
    for d in f.dirs {
        let along = (d[0] * c + d[1] * s).abs().max((-d[0] * s + d[1] * c).abs());
        assert!(along > 0.9999, "{d:?}");
    }
    // A sharp corner: r = 0, the centre is the apex.
    let sharp: Vec<[f64; 2]> = (0..200).map(|k| [k as f64 * 0.1, 0.0]).chain((1..150).map(|k| [0.0, k as f64 * 0.1])).collect();
    let f = fit_corner(&sharp, &fo()).unwrap();
    assert!(f.r == 0.0 && f.apex[0].abs() < 0.01 && f.apex[1].abs() < 0.01, "{}", f.summary());
    // Refused: one straight run, two parallel runs, an arc alone, a corner with its arc missing.
    let line: Vec<[f64; 2]> = (0..200).map(|k| [k as f64 * 0.1, 0.002 * rng.gauss()]).collect();
    assert!(fit_corner(&line, &fo()).is_err());
    let rails: Vec<[f64; 2]> = (0..200).flat_map(|k| [[k as f64 * 0.1, 0.0], [k as f64 * 0.1, 8.0]]).collect();
    assert!(fit_corner(&rails, &fo()).is_err());
    let no_arc: Vec<[f64; 2]> = quarter.iter().copied().filter(|p| p[0] < 24.5 || p[1] < 6.5).collect();
    assert!(matches!(fit_corner(&no_arc, &fo()), Err(FitError::Rejected { .. })), "{:?}", fit_corner(&no_arc, &fo()).map(|f| f.summary()));
}

#[test]
fn rrect_with_chosen_sides_and_corners() {
    // The -x end of the rectangle is missing (a broken wall, or a hole in the scan).
    let pts: Vec<[f64; 2]> = outline(30.0, 12.0, 5.0).into_iter().filter(|p| p[0] > -12.0).collect();
    assert!(fit_rrect(&pts, &fo()).is_err(), "the whole rectangle is not there");
    let o = FitOptions { sides: Some([true, true, false, true]), corners: Some([true, false, false, true]), ..fo() };
    let f = fit_rrect(&pts, &o).unwrap().axis_aligned();
    close(f.r, 5.0, 0.05, "radius from the two corners that are there");
    close(f.size[1], 24.0, 0.05, "width between the two long sides");
    close(f.centre[0] + f.size[0] / 2.0, 30.0, 0.05, "the +x side");
    assert!(f.corner_coverage[0] > 0.9 && f.corner_coverage[3] > 0.9 && f.corner_coverage[1] < 0.1);
    // Asking for a corner that has no points is refused, by name.
    let o = FitOptions { sides: Some([true, true, false, true]), corners: Some([false, true, false, false]), ..fo() };
    match fit_rrect(&pts, &o) {
        Err(FitError::Rejected { reason, .. }) => assert!(reason.contains("-x+y"), "{reason}"),
        other => panic!("{other:?}"),
    }
    // A rectangle on its end: the names follow the axes, not the long side.
    let tall: Vec<[f64; 2]> = outline(30.0, 12.0, 5.0).into_iter().map(|p| [-p[1], p[0]]).collect();
    let f = fit_rrect(&tall, &fo()).unwrap().axis_aligned();
    close(f.size[0], 24.0, 0.05, "extent along x");
    close(f.size[1], 60.0, 0.05, "extent along y");
    assert!(f.rotation_deg.abs() < 0.1);
}

#[test]
fn deviation_in_a_box_is_not_fooled_by_the_box() {
    let s = synthetic(14, 0.02);
    let mut m = tub();
    m.extend(post());
    m.extend(rib());
    let model = index(&m);
    let o = DeviationOptions { scan_samples: 100_000, model_samples: 40_000, ..DeviationOptions::default() };
    let whole = deviation(&[&model], &s.canonical, &o).unwrap();
    assert_eq!(whole.clipped, 0);
    assert_eq!(whole.sorted_abs.len(), whole.samples);
    // histogram: shares fall as the threshold rises, and agree with the percentile
    assert_eq!(whole.beyond.len(), BEYOND.len());
    assert!(whole.beyond.windows(2).all(|w| w[0].1 >= w[1].1), "{:?}", whole.beyond);
    close(whole.share_beyond(whole.value), 0.05, 0.002, "share beyond the p95 value");
    assert!(whole.share_beyond(0.1) < 0.05 && whole.share_beyond(0.0) > 0.9);
    assert!(whole.signed_median.abs() < 0.01 && whole.signed_value <= whole.value + 1e-12);
    let text = whole.text();
    assert!(text.contains("of the absolute distance") && text.contains("signed: median") && text.contains("beyond 0.1 mm:"), "{text}");
    assert!(whole.definition().contains("ABSOLUTE"));
    // A box that cuts through the walls: nothing new appears on its faces.
    let o = DeviationOptions { within: Some(Region::new([-20.0, -100.0, -5.0], [20.0, 100.0, 12.0])), ..o };
    let boxed = deviation(&[&model], &s.canonical, &o).unwrap();
    assert!(boxed.value < 0.1, "p95 in the box {}", boxed.value);
    for r in &boxed.regions {
        assert!(r.signed_max.abs() < 1.0, "a false worst place at {:?}: {}", r.at, r.signed_max);
    }
}

#[test]
fn levelling_a_posed_scan_on_a_face_in_a_box() {
    let s = synthetic(5, 0.02);
    // The pose in use is right but for 1.5 degrees about an axis through the floor.
    let tilt = Rigid::rotation_about([10.0, 0.0, 0.0], [0.6, 0.8, 0.0], 1.5f64.to_radians());
    let scan = s.canonical.transformed(&s.pose);
    let pose = tilt.after(&inverse(&s.pose));
    // the underside, picked by a box in posed coordinates
    let l = level_on_box(&scan, &pose, &Region::new([-30.0, -15.0, -4.0], [30.0, 15.0, 4.0]), &fo()).unwrap();
    close(l.tilt_deg, 1.5, 0.02, "tilt found");
    let off = l.rigid.after(&s.pose).m[2][2].clamp(-1.0, 1.0).acos().to_degrees();
    assert!(off < 0.03, "level again: {off} degrees off; {:?}", l.plane);
    assert_eq!(Rigid::move_rotate(l.mv, l.rotate_deg, [0.0; 3]).apply([3.0, 4.0, 5.0]).map(|x| (x * 1e6).round()), l.rigid.apply([3.0, 4.0, 5.0]).map(|x| (x * 1e6).round()));
    // the face's centre stays where it was
    let before = l.plane.centre;
    let after = level_on_box(&scan, &l.rigid, &Region::new([-30.0, -15.0, -4.0], [30.0, 15.0, 4.0]), &fo()).unwrap();
    assert!(after.tilt_deg < 0.02 && (after.plane.centre[2] - before[2]).abs() < 0.05, "{} {:?} {:?}", after.tilt_deg, after.plane.centre, before);
    close(l.bounds.1[2] - l.bounds.0[2], after.bounds.1[2] - after.bounds.0[2], 0.05, "posed box");
    // a wall is not a face to level on
    assert!(level_on_box(&scan, &pose, &Region::new([-100.0, -100.0, 10.0], [100.0, -15.0, 30.0]), &fo()).is_err());
}

fn inverse(r: &Rigid) -> Rigid {
    let m = [[r.m[0][0], r.m[1][0], r.m[2][0]], [r.m[0][1], r.m[1][1], r.m[2][1]], [r.m[0][2], r.m[1][2], r.m[2][2]]];
    let t = [-(m[0][0] * r.t[0] + m[0][1] * r.t[1] + m[0][2] * r.t[2]), -(m[1][0] * r.t[0] + m[1][1] * r.t[1] + m[1][2] * r.t[2]), -(m[2][0] * r.t[0] + m[2][1] * r.t[1] + m[2][2] * r.t[2])];
    Rigid { m, t }
}
