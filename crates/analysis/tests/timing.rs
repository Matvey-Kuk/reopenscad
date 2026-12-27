//! Speed targets (Apple M2, release). Run with
//! `cargo test -p reopenscad-analysis --release --test timing -- --nocapture`.
//! The limits are only enforced in release builds; other builds print the numbers.
mod common;
use common::*;
use reopenscad_analysis::*;
use reopenscad_geom::testkit::{sphere, translate};
use std::time::Instant;

fn limit(what: &str, ms: f64, max_ms: f64) {
    println!("{what}: {ms:.1} ms (target {max_ms} ms)");
    if !cfg!(debug_assertions) {
        assert!(ms <= max_ms, "{what} took {ms:.1} ms, target {max_ms} ms");
    }
}

fn best_of<T>(n: usize, mut f: impl FnMut() -> T) -> (T, f64) {
    let mut best = f64::INFINITY;
    let mut out = None;
    for _ in 0..n {
        let t = Instant::now();
        out = Some(f());
        best = best.min(t.elapsed().as_secs_f64() * 1e3);
    }
    (out.unwrap(), best)
}

#[test]
fn gap_between_two_100k_meshes() {
    let a = sphere(10.0, 317, 159, 1);
    let b = translate(&sphere(10.0, 317, 159, 2), [20.5, 0.3, 0.2]);
    println!("triangles: {} and {}", a.tris.len(), b.tris.len());
    let ((ia, ib), build) = best_of(3, || (MeshIndex::new(&a), MeshIndex::new(&b)));
    println!("building both indexes: {build:.1} ms");
    let (g, ms) = best_of(5, || gap(&ia, &ib).unwrap());
    assert!(g.distance > 0.4 && g.distance < 0.51, "{}", g.distance);
    limit("gap, two 100k spheres side by side", ms, 100.0);
    limit("gap, the same including both index builds", ms + build, 100.0);
    let (_, ms) = best_of(3, || gap_moved(&ia, &ib, &Rigid::translation([0.1, 0.0, 0.0])).unwrap());
    limit("gap with a move (refit of one index)", ms, 100.0);

    // The hard case: a ball in a spherical void, 0.35 nominal clearance everywhere.
    let hollow = shell(12.0, 10.35, 224, 112);
    let ih = MeshIndex::new(&hollow);
    println!("triangles: {} and {}", a.tris.len(), hollow.tris.len());
    let (g, ms) = best_of(3, || gap(&ia, &ih).unwrap());
    println!("faceted clearance {:.4} (nominal 0.35)", g.distance);
    limit("gap, 100k ball in a 100k hollow ball", ms, 100.0);
    // Threads do not change the answer, down to which triangles are reported.
    for _ in 0..5 {
        assert_eq!(gap(&ia, &ih).unwrap(), g);
    }

    // Overlapping: found at once.
    let c = translate(&a, [5.0, 0.0, 0.0]);
    let ic = MeshIndex::new(&c);
    let (g, ms) = best_of(3, || gap(&ia, &ic).unwrap());
    assert_eq!(g.distance, 0.0);
    limit("gap, two overlapping 100k spheres", ms, 100.0);
    // One inside the other.
    let d = sphere(4.0, 317, 159, 1);
    let id = MeshIndex::new(&d);
    let (g, ms) = best_of(3, || gap(&id, &ia).unwrap());
    assert_eq!((g.distance, g.relation), (0.0, Relation::AInsideB));
    limit("gap, 100k sphere wholly inside another", ms, 100.0);
}

#[test]
fn thickness_of_a_100k_part() {
    let part = shell(30.0, 28.0, 224, 112);
    let ip = MeshIndex::new(&part);
    let (t, ms) = best_of(3, || thickness(&ip, &ThicknessOptions::default()).unwrap());
    println!("triangles {}, samples {}, spacing {}, thickness {:.4}", part.tris.len(), t.samples, t.spacing, t.thickness);
    assert!(t.thickness > 1.9 && t.thickness < 2.0);
    limit("thickness, 100k hollow ball, default spacing", ms, 1000.0);
    let big = shell(120.0, 117.0, 224, 112);
    let ib = MeshIndex::new(&big);
    let (t, ms) = best_of(2, || thickness(&ib, &ThicknessOptions::default()).unwrap());
    println!("triangles {}, samples {}, spacing {}, thickness {:.4}", big.tris.len(), t.samples, t.spacing, t.thickness);
    limit("thickness, 100k hollow ball 240 mm across, default spacing", ms, 1000.0);
}

#[test]
fn travel_of_a_20k_lid_in_a_50k_case() {
    let outer = grid_box([0.0; 3], [40.0, 30.0, 20.0], 46);
    let pocket = grid_box([2.0, 2.0, 2.0], [38.0, 28.0, 21.0], 46);
    let t0 = Instant::now();
    let case = diff(&outer, &pocket);
    println!("case: {} triangles (boolean took {:.0} ms)", case.tris.len(), t0.elapsed().as_secs_f64() * 1e3);
    let o = TravelOptions::default();
    let ic = MeshIndex::new(&case);
    for (name, lid) in [
        ("0.2 clearance", grid_box([2.2, 2.2, 10.0], [37.8, 27.8, 22.0], 41)),
        ("sliding fit", grid_box([2.0, 2.0, 10.0], [38.0, 28.0, 22.0], 41)),
    ] {
        let il = MeshIndex::new(&lid);
        println!("lid: {} triangles", lid.tris.len());
        let (t, ms) = best_of(3, || travel_path(&il, &[&ic], &[[0.0, 0.0, -20.0]], &o).unwrap());
        assert_eq!(t.reached, 8.0);
        limit(&format!("travel, lid pushed in until it seats ({name})"), ms, 1000.0);
        let (t, ms) = best_of(3, || travel_path(&il, &[&ic], &[[0.0, 0.0, 40.0]], &o).unwrap());
        assert!(t.is_free());
        limit(&format!("travel, lid lifted out, free ({name})"), ms, 1000.0);
        let (t, ms) = best_of(1, || travel_path(&il, &[&ic], &[[0.0, 0.0, -20.0]], &TravelOptions { threads: 1, ..o }).unwrap());
        assert_eq!(t.reached, 8.0);
        println!("  the same on one thread: {ms:.1} ms");
        let (t, ms) = best_of(1, || travel_rotate(&il, &[&ic], [2.0, 0.0, 22.0], [0.0, 1.0, 0.0], -90.0, &o).unwrap());
        println!("  hinged open about its top edge: reached {:.4} deg in {ms:.1} ms", t.reached);
    }
}
