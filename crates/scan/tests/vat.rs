//! The real scan. Run with
//! `cargo test -p reopenscad-scan --release --test vat -- --ignored --nocapture --test-threads=1`.
use reopenscad_scan::*;
use std::path::PathBuf;

fn vat() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var("HOME").ok()?).join("Desktop/Mesh_FormlabsVat.stl");
    p.exists().then_some(p)
}

fn cache_dir() -> PathBuf {
    std::env::temp_dir().join("reopenscad-scan-test-cache")
}

#[test]
#[ignore]
fn vat_import_and_cache() {
    let Some(path) = vat() else { return };
    let dir = cache_dir();
    let _ = std::fs::remove_dir_all(&dir);
    let s = open(&path, Some(&dir)).unwrap();
    println!("import: {:?}", s.timings);
    assert_eq!(s.origin, Origin::Imported);
    let r = &s.report;
    println!("{} tris in file, {} kept, {} verts, {} components {:?}, open edges {} in {} loops ({:.1} mm), non-manifold {}, inconsistent {}, dropped {} degenerate {} non-finite", r.source_triangles, r.triangles, r.vertices, r.components, r.largest_components, r.open_edges, r.boundary_loop_count, r.open_length, r.non_manifold_edges, r.inconsistent_edges, r.dropped_degenerate, r.dropped_nonfinite);
    println!("bounds {:?} area {:.0} volume {:?}", r.bounds, r.area, r.volume);
    for l in r.boundary_loops.iter().take(5) {
        println!("  loop {:.1} mm, {} edges at {:.1?}", l.length, l.edges, l.centre);
    }
    let size = std::fs::metadata(s.cache_file.as_ref().unwrap()).unwrap().len();
    println!("cache file {:.0} MB", size as f64 / 1e6);
    let mut best = f64::INFINITY;
    for _ in 0..3 {
        let c = open(&path, Some(&dir)).unwrap();
        assert_eq!(c.origin, Origin::Cache);
        assert_eq!(c.report, s.report);
        assert_eq!(c.index.tris().len(), s.index.tris().len());
        println!("cached: {:?}", c.timings);
        best = best.min(c.timings.total_ms);
    }
    assert!(best < 1000.0, "cached load took {best:.0} ms");
}

fn ms(t: std::time::Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

#[test]
#[ignore]
fn vat_pose_sections_fits_features_compare() {
    use reopenscad_analysis::MeshIndex;
    use reopenscad_geom::testkit;
    use std::time::Instant;
    let Some(path) = vat() else { return };
    let s = open(&path, Some(&cache_dir())).unwrap();
    println!("open ({:?}): {:.0} ms", s.origin, s.timings.total_ms);

    let t = Instant::now();
    let pose = propose_pose(&s.index).unwrap();
    println!("pose proposal: {:.0} ms", ms(t));
    let t = Instant::now();
    let posed = s.index.transformed(&pose.rigid);
    println!("posing the index: {:.0} ms", ms(t));
    let (lo, hi) = posed.bounds().unwrap();
    println!("posed bounds {:.1?} .. {:.1?}", lo, hi);

    let t = Instant::now();
    let f = features(&posed, &FeatureOptions::default()).unwrap();
    println!("features: {:.0} ms", ms(t));
    print!("{}", report_text("Mesh_FormlabsVat.stl", &s.report, Some(&pose), Some((&f, true))));

    for z in [4.0, 7.0, 10.0, 14.0, 18.0, 22.0, 25.0, 28.0] {
        let t = Instant::now();
        let cut = section_z(&posed, z, None);
        let dt = ms(t);
        let open = cut.outlines.len() - cut.closed_count();
        println!("section z={z:.1}: {} outlines ({} open), {:.0} mm, {:.1} ms", cut.outlines.len(), open, cut.total_length(), dt);
        for (name, side) in [("outside", Side::Outer), ("inside", Side::Inner)] {
            let t = Instant::now();
            match rrect_at(&posed, z, None, side, &FitOptions::default()) {
                Ok(r) => println!("  rrect {name}: OK {} ({:.0} ms)", r.summary(), ms(t)),
                Err(e) => println!("  rrect {name}: {e} ({:.0} ms)", ms(t)),
            }
        }
    }
    let t = Instant::now();
    let h = heights(&posed, Some(0.5), None).unwrap();
    println!("heights 0.5 mm: {} x {}, {:.0}% covered, {:.0} ms", h.nx, h.ny, 100.0 * h.coverage(), ms(t));
    let t = Instant::now();
    let p = points(&posed, None, 1_000_000);
    println!("1M points: {:.0} ms ({})", ms(t), p.len());
    let t = Instant::now();
    let hits = ray(&posed, [lo[0] - 10.0, 0.5 * (lo[1] + hi[1]), 0.5 * (lo[2] + hi[2])], [1.0, 0.0, 0.0], None);
    println!("ray: {} hits, {:.2} ms", hits.len(), ms(t));

    // Compare against a ~100k-triangle model: a ball the size of the scan (only the timing
    // means anything).
    let c = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]), 0.5 * (lo[2] + hi[2])];
    let ball = testkit::translate(&testkit::sphere(0.4 * (hi[0] - lo[0]), 320, 160, 0), c);
    let model = MeshIndex::new(&ball);
    let t = Instant::now();
    let d = deviation(&[&model], &posed, &DeviationOptions::default()).unwrap();
    let dt = ms(t);
    println!("compare 5M scan with {} triangle model: {:.0} ms; p95 {:.2}, {} regions (+{} more), uncovered {:.0} of {:.0} mm2", model.len(), dt, d.value, d.regions.len(), d.regions_left_out, d.uncovered_area, d.model_area);
    assert!(dt < 30_000.0);
    // The scan against itself: zero everywhere, nothing uncovered.
    let t = Instant::now();
    let z = deviation(&[&posed], &posed, &DeviationOptions { scan_samples: 100_000, model_samples: 50_000, ..DeviationOptions::default() }).unwrap();
    println!("scan against itself: {:.0} ms; p95 {:.4}, max {:.4}, uncovered {:.1}", ms(t), z.value, z.max.0.max(-z.min.0), z.uncovered_area);
}

/// Writes the vat in its proposed pose as a binary STL to `$VAT_POSED_OUT` (a scratch path),
/// for looking at sections with the renderer.
#[test]
#[ignore]
fn vat_write_posed() {
    let (Some(path), Ok(out)) = (vat(), std::env::var("VAT_POSED_OUT")) else { return };
    let s = open(&path, Some(&cache_dir())).unwrap();
    let pose = propose_pose(&s.index).unwrap();
    let posed = s.index.transformed(&pose.rigid);
    let mut b = vec![0u8; 80];
    b.extend_from_slice(&(posed.len() as u32).to_le_bytes());
    for i in 0..posed.len() as u32 {
        b.extend_from_slice(&[0u8; 12]);
        for p in posed.tri(i) {
            for x in p {
                b.extend_from_slice(&(x as f32).to_le_bytes());
            }
        }
        b.extend_from_slice(&[0u8; 2]);
    }
    std::fs::write(out, b).unwrap();
}
