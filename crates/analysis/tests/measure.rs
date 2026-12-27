mod common;
use common::*;
use reopenscad_analysis::tritri::{tri_tri_closest, tri_tri_intersect};
use reopenscad_analysis::*;
use reopenscad_geom::testkit::{self, prism, sphere, transform, translate, Rng};
use reopenscad_geom::Mesh;
use std::f64::consts::PI;

fn ix(m: &Mesh) -> MeshIndex {
    m.validate().expect("valid test mesh");
    MeshIndex::new(m)
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn brute_gap(a: &Mesh, b: &Mesh) -> f64 {
    let mut best = f64::INFINITY;
    for i in 0..a.tris.len() {
        for j in 0..b.tris.len() {
            let (ta, tb) = (a.tri(i), b.tri(j));
            if tri_tri_intersect(&ta, &tb) {
                return 0.0;
            }
            best = best.min(tri_tri_closest(&ta, &tb).0);
        }
    }
    best.sqrt()
}

// ---------------------------------------------------------------- gap

#[test]
fn gap_boxes_apart_and_touching() {
    let a = boxm([0.0; 3], [10.0; 3]);
    let b = boxm([13.0, 2.0, 2.0], [20.0, 8.0, 8.0]);
    let g = gap(&ix(&a), &ix(&b)).unwrap();
    assert_eq!(g.distance, 3.0);
    assert_eq!(g.relation, Relation::Apart);
    assert_eq!(g.point_a[0], 10.0);
    assert_eq!(g.point_b[0], 13.0);
    assert_eq!(g.at()[0], 11.5);

    // Touching exactly on a face, on an edge and at a corner.
    for shift in [[10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [10.0, 10.0, 10.0]] {
        let g = gap(&ix(&a), &ix(&translate(&a, shift))).unwrap();
        assert_eq!(g.distance, 0.0, "{shift:?}");
        assert_eq!(g.relation, Relation::Contact);
    }
    // Overlapping.
    let g = gap(&ix(&a), &ix(&translate(&a, [5.0, 5.0, 5.0]))).unwrap();
    assert_eq!((g.distance, g.relation), (0.0, Relation::Contact));
    // Diagonal corner to corner.
    let g = gap(&ix(&a), &ix(&translate(&a, [11.0, 12.0, 12.0]))).unwrap();
    assert!(close(g.distance, 3.0, 1e-12));
}

#[test]
fn gap_one_wholly_inside_the_other() {
    let big = sphere(20.0, 24, 12, 1);
    let small = translate(&sphere(3.0, 12, 6, 2), [4.0, 1.0, -2.0]);
    let g = gap(&ix(&small), &ix(&big)).unwrap();
    assert_eq!((g.distance, g.relation), (0.0, Relation::AInsideB));
    let g = gap(&ix(&big), &ix(&small)).unwrap();
    assert_eq!((g.distance, g.relation), (0.0, Relation::BInsideA));
    // Inside the void of a hollow ball it is apart again, and the gap is the true faceted one.
    let hollow = shell(20.0, 10.0, 24, 12);
    let g = gap(&ix(&small), &ix(&hollow)).unwrap();
    assert_eq!(g.relation, Relation::Apart);
    assert!(close(g.distance, brute_gap(&small, &hollow), 1e-12));
    assert!(g.distance > 1.0 && g.distance < 10.0 - 3.0 - 4.0);
}

#[test]
fn gap_reports_the_faceted_clearance_not_the_nominal_one() {
    // A 64-gon pin of radius 5 in a 16-gon hole of radius 5.35: nominal clearance 0.35, but the
    // hole's flats sit at 5.35 cos(pi/16) and the pin has corners right under their middles.
    let pin = cyl(64, 5.0, -5.0, 25.0);
    let block = diff(&boxm([-10.0, -10.0, 0.0], [10.0, 10.0, 20.0]), &cyl(16, 5.35, -1.0, 21.0));
    let g = gap(&ix(&pin), &ix(&block)).unwrap();
    let expect = 5.35 * (PI / 16.0).cos() - 5.0;
    assert!(close(g.distance, expect, 1e-12), "{} vs {}", g.distance, expect);
    assert!(expect < 0.25, "about 0.247, well under the nominal 0.35");
    assert_eq!(g.relation, Relation::Apart);
    // The closest points are a pin corner and a point on a hole flat.
    let r = |p: [f64; 3]| (p[0] * p[0] + p[1] * p[1]).sqrt();
    assert!(close(r(g.point_a), 5.0, 1e-9));
    assert!(close(r(g.point_b), 5.35 * (PI / 16.0).cos(), 1e-9));
    // Same number of facets, aligned: the clearance shrinks by cos(pi/n) only.
    let block = diff(&boxm([-10.0, -10.0, 0.0], [10.0, 10.0, 20.0]), &cyl(64, 5.35, -1.0, 21.0));
    let g = gap(&ix(&pin), &ix(&block)).unwrap();
    assert!(close(g.distance, 0.35 * (PI / 64.0).cos(), 1e-12), "{}", g.distance);
}

#[test]
fn gap_concentric_spheres_and_boxes() {
    let ball = sphere(10.0, 48, 24, 1);
    let hollow = shell(12.0, 10.35, 12, 6);
    let g = gap(&ix(&ball), &ix(&hollow)).unwrap();
    let brute = brute_gap(&ball, &hollow);
    assert!(close(g.distance, brute, 1e-12), "{} vs {}", g.distance, brute);
    assert!(g.distance < 0.35, "coarse facets of the void cut into the nominal 0.35: {}", g.distance);
    // Box in a box-shaped void: exact.
    let inner = boxm([-5.0; 3], [5.0; 3]);
    let outer = concat(&boxm([-8.0; 3], [8.0; 3]), &flipped(&boxm([-5.25, -5.5, -6.0], [5.25, 5.5, 6.0])));
    let g = gap(&ix(&inner), &ix(&outer)).unwrap();
    assert_eq!(g.distance, 0.25);
}

#[test]
fn gap_matches_brute_force_on_random_pairs_and_is_deterministic() {
    let mut rng = Rng::new(7);
    let mut apart = 0;
    for _ in 0..60 {
        let a = testkit::random_shape(&mut rng, 1);
        let b = testkit::random_shape(&mut rng, 2);
        let a = testkit::random_pose(&mut rng, &a, 1.0);
        let off = [rng.range(-3.0, 3.0), rng.range(-3.0, 3.0), rng.range(-3.0, 3.0)];
        let b = translate(&testkit::random_pose(&mut rng, &b, 1.0), off);
        if a.validate().is_err() || b.validate().is_err() {
            continue;
        }
        let (ia, ib) = (MeshIndex::new(&a), MeshIndex::new(&b));
        let g = gap(&ia, &ib).unwrap();
        let brute = brute_gap(&a, &b);
        if brute > 0.0 {
            apart += 1;
            if g.relation == Relation::Apart {
                assert!(close(g.distance, brute, 1e-12 * (1.0 + brute)), "{} vs {}", g.distance, brute);
                assert!(close(testkit_dist(g.point_a, g.point_b), g.distance, 1e-12));
            } else {
                assert_ne!(g.relation, Relation::Contact);
            }
        } else {
            assert_eq!((g.distance, g.relation), (0.0, Relation::Contact));
        }
        // Same answer again, and with the arguments swapped.
        assert_eq!(gap(&ia, &ib).unwrap(), g);
        let h = gap(&ib, &ia).unwrap();
        assert!(close(h.distance, g.distance, 1e-12));
    }
    assert!(apart > 5, "the sample must include separated pairs: {apart}");
}

fn testkit_dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[test]
fn gap_with_a_move_and_a_rotation() {
    let a = boxm([0.0; 3], [10.0; 3]);
    let b = boxm([12.0, 0.0, 0.0], [20.0, 10.0, 10.0]);
    let (ia, ib) = (ix(&a), ix(&b));
    assert_eq!(gap(&ia, &ib).unwrap().distance, 2.0);
    assert_eq!(gap_moved(&ia, &ib, &Rigid::translation([1.5, 0.0, 0.0])).unwrap().distance, 0.5);
    assert_eq!(gap_moved(&ia, &ib, &Rigid::translation([2.0, 0.0, 0.0])).unwrap().distance, 0.0);
    // Turned 45 degrees about z through its centre, the corner reaches out by 5 sqrt(2) - 5.
    let pose = Rigid::move_rotate([-2.0, 0.0, 0.0], [0.0, 0.0, 45.0], [5.0, 5.0, 5.0]);
    let g = gap_moved(&ia, &ib, &pose).unwrap();
    assert!(close(g.distance, 4.0 - (5.0 * 2f64.sqrt() - 5.0), 1e-12), "{}", g.distance);
}

#[test]
fn empty_inputs_are_unknown() {
    let a = ix(&boxm([0.0; 3], [1.0; 3]));
    let e = MeshIndex::new(&Mesh::new());
    assert!(matches!(gap(&a, &e), Err(Unknown::Empty(_))));
    assert!(matches!(gap(&e, &a), Err(Unknown::Empty(_))));
    assert!(matches!(travel_path(&e, &[&a], &[[1.0, 0.0, 0.0]], &TravelOptions::default()), Err(Unknown::Empty(_))));
    assert!(matches!(thickness(&e, &ThicknessOptions::default()), Err(Unknown::Empty(_))));
    assert!(matches!(overhang(&Mesh::new(), 45.0), Err(Unknown::Empty(_))));
    assert!(matches!(edges(&Mesh::new(), 60.0), Err(Unknown::Empty(_))));
    assert!(matches!(volume(&Mesh::new()), Err(Unknown::Empty(_))));
    assert!(matches!(overlap(&Mesh::new(), &boxm([0.0; 3], [1.0; 3])), Err(Unknown::Empty(_))));
    assert!(matches!(thickness_2d(&[], &ThicknessOptions::default()), Err(Unknown::Empty(_))));
    assert_eq!(Unknown::Empty("part").to_string(), "the part is empty");
}

// ---------------------------------------------------------------- overlap

#[test]
fn overlap_volume_and_place() {
    let a = boxm([0.0; 3], [10.0; 3]);
    let o = overlap(&a, &translate(&a, [5.0, 0.0, 0.0])).unwrap();
    assert!(close(o.volume, 500.0, 1e-9));
    assert_eq!(o.bounds, Some(([5.0, 0.0, 0.0], [10.0, 10.0, 10.0])));
    let c = o.centroid.unwrap();
    assert!(close(c[0], 7.5, 1e-9) && close(c[1], 5.0, 1e-9) && close(c[2], 5.0, 1e-9));
    // Touching and apart share nothing.
    assert_eq!(overlap(&a, &translate(&a, [10.0, 0.0, 0.0])).unwrap().volume, 0.0);
    assert_eq!(overlap(&a, &translate(&a, [30.0, 0.0, 0.0])).unwrap().volume, 0.0);
    // One inside the other shares the smaller one.
    let small = boxm([2.0; 3], [4.0; 3]);
    assert!(close(overlap(&a, &small).unwrap().volume, 8.0, 1e-9));
}

// ---------------------------------------------------------------- point in mesh, rays, sections

#[test]
fn locate_is_exact_on_faces_edges_and_corners() {
    let c = ix(&boxm([0.0; 3], [10.0; 3]));
    assert_eq!(c.locate([5.0, 5.0, 5.0]), Location::Inside);
    assert_eq!(c.locate([5.0, 5.0, 10.0]), Location::Boundary);
    assert_eq!(c.locate([0.0, 5.0, 0.0]), Location::Boundary);
    assert_eq!(c.locate([10.0, 10.0, 10.0]), Location::Boundary);
    assert_eq!(c.locate([5.0, 5.0, 10.0 + 1e-13]), Location::Outside);
    assert_eq!(c.locate([5.0, 5.0, 10.0 - 1e-13]), Location::Inside);
    assert_eq!(c.locate([-1.0, 5.0, 5.0]), Location::Outside);
    assert_eq!(c.locate([10.0, 11.0, 10.0]), Location::Outside);
    // A point in a void is outside the solid.
    let hollow = ix(&shell(20.0, 10.0, 24, 12));
    assert_eq!(hollow.locate([0.0, 0.0, 0.0]), Location::Outside);
    assert_eq!(hollow.locate([0.0, 0.0, 15.0]), Location::Inside);
    // Agreement with the kernel's independent brute-force test.
    let mut rng = Rng::new(3);
    let blob = testkit::blob(&mut rng, 60, 1);
    let bi = ix(&blob);
    let (mut inside, mut outside) = (0, 0);
    for _ in 0..2000 {
        let p = [rng.range(-1.5, 1.5), rng.range(-1.5, 1.5), rng.range(-1.5, 1.5)];
        match (bi.locate(p), testkit::locate(&blob, p)) {
            (Location::Inside, testkit::Where::Inside) => inside += 1,
            (Location::Outside, testkit::Where::Outside) => outside += 1,
            other => panic!("disagreement at {p:?}: {other:?}"),
        }
    }
    assert!(inside > 50 && outside > 50, "{inside} {outside}");
}

#[test]
fn nearest_ray_and_box_queries() {
    let c = ix(&boxm([0.0; 3], [10.0; 3]));
    let n = c.nearest([5.0, 5.0, 14.0]).unwrap();
    assert_eq!((n.point, n.distance), ([5.0, 5.0, 10.0], 4.0));
    let n = c.nearest([13.0, 14.0, 5.0]).unwrap();
    assert_eq!((n.point, n.distance), ([10.0, 10.0, 5.0], 5.0));
    assert!(c.nearest_within([5.0, 5.0, 14.0], 3.0).is_none());
    let hits = c.ray([5.0, 4.0, -5.0], [0.0, 0.0, 2.0], f64::INFINITY);
    assert_eq!(hits.len(), 2);
    assert_eq!((hits[0].t, hits[0].normal, hits[0].entering), (5.0, [0.0, 0.0, -1.0], true));
    assert_eq!((hits[1].t, hits[1].normal, hits[1].entering), (15.0, [0.0, 0.0, 1.0], false));
    assert_eq!(hits[1].point, [5.0, 4.0, 10.0]);
    assert_eq!(c.ray([5.0, 4.0, -5.0], [0.0, 0.0, 1.0], 7.0).len(), 1);
    assert!(c.ray([5.0, 4.0, -5.0], [0.0, 0.0, -1.0], f64::INFINITY).is_empty());
    let mut count = 0;
    c.in_box(&([-1.0, -1.0, 9.5], [11.0, 11.0, 12.0]), |_| count += 1);
    assert!(count >= 2 && count <= 10, "{count}");
}

#[test]
fn section_gives_closed_outlines() {
    let c = ix(&boxm([0.0; 3], [10.0; 3]));
    let s = c.section([0.0, 0.0, 4.0], [0.0, 0.0, 1.0]);
    assert_eq!((s.loops.len(), s.open_chains), (1, 0));
    assert!(close(s.area, 100.0, 1e-9), "{}", s.area);
    // Exactly through the bottom face still closes (points on the plane count as above).
    let s = c.section([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    assert_eq!(s.open_chains, 0);
    // A tube: outer loop and hole.
    let t = ix(&tube(32, 10.0, 8.0, 0.0, 30.0));
    let s = t.section([0.0, 0.0, 12.5], [0.0, 0.0, 1.0]);
    assert_eq!((s.loops.len(), s.open_chains), (2, 0));
    let ngon = |r: f64| 0.5 * 32.0 * r * r * (2.0 * PI / 32.0).sin();
    assert!(close(s.area, ngon(10.0) - ngon(8.0), 1e-9), "{}", s.area);
    // An oblique plane through a cube.
    let s = c.section([5.0, 5.0, 5.0], [1.0, 1.0, 1.0]);
    assert_eq!((s.loops.len(), s.open_chains), (1, 0));
    assert!(close(s.area, 0.75 * 3f64.sqrt() * 100.0, 1e-9), "hexagon: {}", s.area);
    // Missing the part.
    assert!(c.section([0.0, 0.0, 40.0], [0.0, 0.0, 1.0]).loops.is_empty());
}

// ---------------------------------------------------------------- simple measures

#[test]
fn bounds_volume_area_centroid() {
    let b = boxm([1.0, 2.0, 3.0], [5.0, 4.0, 9.0]);
    assert_eq!(bounds(&b).unwrap(), ([1.0, 2.0, 3.0], [5.0, 4.0, 9.0]));
    assert!(close(volume(&b).unwrap(), 48.0, 1e-12));
    assert!(close(area(&b).unwrap(), 2.0 * (8.0 + 24.0 + 12.0), 1e-12));
    let c = centroid(&b).unwrap();
    assert!(close(c[0], 3.0, 1e-12) && close(c[1], 3.0, 1e-12) && close(c[2], 6.0, 1e-12));
    // L-shape: the centre of volume is not the centre of the box.
    let l = union(&boxm([0.0; 3], [10.0, 10.0, 2.0]), &boxm([0.0; 3], [2.0, 10.0, 10.0]));
    let c = centroid(&l).unwrap();
    let (v1, v2) = (200.0, 160.0);
    assert!(close(c[0], (v1 * 5.0 + v2 * 1.0) / (v1 + v2), 1e-9), "{c:?}");
    assert!(close(c[2], (v1 * 1.0 + v2 * 6.0) / (v1 + v2), 1e-9), "{c:?}");
}

// ---------------------------------------------------------------- thickness

fn thick(m: &Mesh) -> Thickness {
    thickness(&ix(m), &ThicknessOptions::default()).unwrap()
}

#[test]
fn thickness_of_plate_tube_and_wedge() {
    let plate = boxm([0.0; 3], [40.0, 30.0, 2.0]);
    let t = thick(&plate);
    assert!(close(t.thickness, 2.0, 1e-12));
    assert_eq!(t.spacing, 0.5);
    assert!(t.samples >= 12 && t.wall_samples > 0); // parallel faces need one sample each
    assert!(close((t.at[2] - t.opposite[2]).abs(), 2.0, 1e-12));

    // A tube with aligned facets: wall (R - r) cos(pi/n).
    let t = thick(&tube(64, 10.0, 8.0, 0.0, 30.0));
    assert!(close(t.thickness, 2.0 * (PI / 64.0).cos(), 1e-9), "{}", t.thickness);

    // A 45-degree wedge: its sharp edges are not walls; the only opposing faces are its ends.
    let wedge = extrude_xz(&[[0.0, 0.0], [20.0, 0.0], [0.0, 20.0]], 0.0, 7.0);
    let t = thick(&wedge);
    assert!(close(t.thickness, 7.0, 1e-12), "wedge: {}", t.thickness);

    // A plate with 45-degree chamfers down to a knife edge at the bottom corners.
    let cham = extrude_xz(&[[0.0, 0.0], [20.0, 0.0], [23.0, 3.0], [-3.0, 3.0]], 0.0, 50.0);
    let t = thick(&cham);
    assert!(close(t.thickness, 3.0, 1e-12), "chamfer: {}", t.thickness);

    // A cube with nothing thin: its own size.
    assert!(close(thick(&boxm([0.0; 3], [9.0, 8.0, 7.0])).thickness, 7.0, 1e-12));
}

#[test]
fn thickness_finds_the_thin_spot_and_says_where() {
    // A box with a pocket leaving a 1.2 mm floor and 3 mm walls; a second pocket from the side
    // leaves a 0.8 mm web between the two.
    let body = boxm([0.0; 3], [40.0, 30.0, 20.0]);
    let a = diff(&body, &boxm([3.0, 3.0, 1.2], [20.0, 27.0, 21.0]));
    let t = thick(&a);
    assert!(close(t.thickness, 1.2, 1e-9), "{}", t.thickness);
    assert!(t.at[0] > 3.0 && t.at[0] < 20.0 && (t.at[2] == 0.0 || close(t.at[2], 1.2, 1e-12)));
    let b = diff(&a, &boxm([20.8, 3.0, 3.0], [41.0, 27.0, 17.0]));
    let t = thick(&b);
    assert!(close(t.thickness, 0.8, 1e-9), "{}", t.thickness);
    assert!(close(t.at[0], 20.0, 1e-12) || close(t.at[0], 20.8, 1e-12), "{:?}", t.at);
    // Coarser sampling is reported, and still finds a wall this large.
    let t = thickness(&ix(&b), &ThicknessOptions { spacing: Some(3.0), ..Default::default() }).unwrap();
    assert_eq!(t.spacing, 3.0);
    assert!(close(t.thickness, 0.8, 1e-9));
    // Same answer on one thread and on many.
    let one = thickness(&ix(&b), &ThicknessOptions { threads: 1, ..Default::default() }).unwrap();
    let many = thickness(&ix(&b), &ThicknessOptions { threads: 7, ..Default::default() }).unwrap();
    assert_eq!(one, many);
}

#[test]
fn thickness_of_a_ball_has_no_false_thin_spots() {
    let t = thick(&sphere(10.0, 48, 24, 1));
    assert!(t.thickness > 19.0 && t.thickness <= 20.0, "{}", t.thickness);
}

#[test]
fn thickness_2d_strokes() {
    let o = ThicknessOptions::default();
    let rect = vec![vec![[0.0, 0.0], [10.0, 0.0], [10.0, 2.0], [0.0, 2.0]]];
    let t = thickness_2d(&rect, &o).unwrap();
    assert!(close(t.thickness, 2.0, 1e-12));
    // Clockwise input gives the same.
    let cw = vec![rect[0].iter().rev().copied().collect::<Vec<_>>()];
    assert!(close(thickness_2d(&cw, &o).unwrap().thickness, 2.0, 1e-12));
    // A ring: outer and inner circle with aligned facets.
    let circle = |r: f64| (0..64).map(|k| [r * (2.0 * PI * k as f64 / 64.0).cos(), r * (2.0 * PI * k as f64 / 64.0).sin()]).collect::<Vec<_>>();
    let t = thickness_2d(&[circle(10.0), circle(9.0)], &o).unwrap();
    assert!(close(t.thickness, (PI / 64.0).cos(), 1e-9), "{}", t.thickness);
    // An L with a 1.5 stroke and a 3 stroke.
    let l = vec![vec![[0.0, 0.0], [12.0, 0.0], [12.0, 1.5], [3.0, 1.5], [3.0, 9.0], [0.0, 9.0]]];
    let t = thickness_2d(&l, &o).unwrap();
    assert!(close(t.thickness, 1.5, 1e-12), "{}", t.thickness);
    assert!(t.at[0] > 3.0, "in the thin arm: {:?}", t.at);
    // A triangle has corners but no stroke.
    let tri = vec![vec![[0.0, 0.0], [10.0, 0.0], [0.0, 10.0]]];
    assert!(matches!(thickness_2d(&tri, &o), Err(Unknown::NoWalls(_))));
}

// ---------------------------------------------------------------- overhang

#[test]
fn overhang_of_a_t_and_a_chamfer() {
    let t = union(&boxm([-5.0, 0.0, 0.0], [5.0, 10.0, 20.0]), &boxm([-20.0, 0.0, 20.0], [20.0, 10.0, 30.0]));
    let o = overhang(&t, 45.0).unwrap();
    assert!(close(o.area, 300.0, 1e-9), "{}", o.area);
    assert_eq!(o.bed_z, 0.0);
    assert_eq!((o.regions.len(), o.region_count), (2, 2));
    for r in &o.regions {
        assert!(close(r.area, 150.0, 1e-9));
        assert!(close(r.centroid[0].abs(), 12.5, 1e-9) && close(r.centroid[2], 20.0, 1e-12));
        assert_eq!((r.height, r.steepest_deg), (20.0, 90.0));
    }
    // Upside down it prints flat.
    let flipped = transform(&t, &testkit::rotation([1.0, 0.0, 0.0], PI), [0.0; 3]);
    assert!(close(overhang(&flipped, 45.0).unwrap().area, 0.0, 1e-9));

    // 45-degree chamfers at the bottom: fine at 45, in need of support at 40.
    let c = extrude_xz(&[[-5.0, 0.0], [5.0, 0.0], [10.0, 5.0], [10.0, 20.0], [-10.0, 20.0], [-10.0, 5.0]], 0.0, 30.0);
    assert_eq!(overhang(&c, 45.0).unwrap().area, 0.0);
    let o = overhang(&c, 40.0).unwrap();
    assert!(close(o.area, 2.0 * 5.0 * 2f64.sqrt() * 30.0, 1e-9), "{}", o.area);
    assert!(close(o.regions[0].steepest_deg, 45.0, 1e-9));
    // The same chamfer rotated by an awkward angle about z stays at exactly 45.
    let turned = transform(&c, &testkit::rotation([0.0, 0.0, 1.0], 0.3), [3.0, 4.0, 5.0]);
    assert_eq!(overhang(&turned, 45.0).unwrap().area, 0.0);
    // A cube on the bed needs nothing; lifted pose does not matter (the bed is its lowest z).
    assert_eq!(overhang(&boxm([0.0, 0.0, 7.0], [5.0, 5.0, 9.0]), 45.0).unwrap().area, 0.0);
}

// ---------------------------------------------------------------- edges

#[test]
fn edges_of_cube_rounded_cube_and_cylinder() {
    let e = edges(&boxm([0.0; 3], [10.0; 3]), 60.0).unwrap();
    assert_eq!((e.chains.len(), e.edge_count), (12, 12));
    assert!(close(e.total_length, 120.0, 1e-12));
    for c in &e.chains {
        assert!(c.convex && !c.closed && c.points.len() == 2);
        assert!(close(c.length, 10.0, 1e-12) && close(c.max_angle_deg, 90.0, 1e-9));
        // The midpoint of a cube edge has two coordinates at the faces and one at 5.
        let mids = c.position.iter().filter(|&&x| x == 5.0).count();
        assert_eq!(mids, 1, "{:?}", c.position);
    }
    let r = edges(&rounded_cube(4.0, 1.0, 32, 16), 60.0).unwrap();
    assert_eq!((r.chains.len(), r.edge_count), (0, 0));
    // But with a threshold under its facet angle everything shows.
    assert!(edges(&rounded_cube(4.0, 1.0, 32, 16), 5.0).unwrap().edge_count > 100);

    // A cylinder: two closed rims.
    let e = edges(&prism(64, 5.0, 10.0, 1), 60.0).unwrap();
    assert_eq!(e.chains.len(), 2);
    for c in &e.chains {
        assert!(c.closed && c.convex && c.points.len() == 64);
        assert!(close(c.length, 64.0 * 2.0 * 5.0 * (PI / 64.0).sin(), 1e-9));
    }
    // A pocket has inside corners too: 12 outer edges, 4 rim edges, 4 + 4 inside the pocket.
    let p = diff(&boxm([0.0; 3], [10.0; 3]), &boxm([3.0, 3.0, 5.0], [7.0, 7.0, 11.0]));
    let e = edges(&p, 60.0).unwrap();
    let concave: Vec<_> = e.chains.iter().filter(|c| !c.convex).collect();
    assert_eq!(concave.len(), 8, "4 vertical and 4 floor edges");
    assert!(close(concave.iter().map(|c| c.length).sum::<f64>(), 4.0 * 5.0 + 4.0 * 4.0, 1e-9));
    let rim: Vec<_> = e.chains.iter().filter(|c| c.convex && c.points.iter().all(|p| p[2] == 10.0 && p[0] > 0.0 && p[0] < 10.0)).collect();
    assert!(close(rim.iter().map(|c| c.length).sum::<f64>(), 16.0, 1e-9));
}

/// A mesh written as hex bit patterns: `nv nt`, then vertices, then `a b c src` per triangle.
fn load_mesh(text: &str) -> Mesh {
    let mut lines = text.lines();
    let mut head = lines.next().unwrap().split_whitespace().map(|x| x.parse::<usize>().unwrap());
    let (nv, nt) = (head.next().unwrap(), head.next().unwrap());
    let mut m = Mesh::new();
    for _ in 0..nv {
        let v: Vec<f64> = lines.next().unwrap().split_whitespace().map(|h| f64::from_bits(u64::from_str_radix(h, 16).unwrap())).collect();
        m.verts.push([v[0], v[1], v[2]]);
    }
    for _ in 0..nt {
        let t: Vec<u32> = lines.next().unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect();
        m.tris.push([t[0], t[1], t[2]]);
        m.src.push(t[3]);
    }
    m
}

/// A box with a hinge sleeve (wall 1.9 mm), as the boolean engine built it: valid and closed,
/// but three of its triangles are three points on a line whose rounded normal points INTO the
/// face next to them (triangle 168 has normal -x in the face x = 37.24, whose normal is +x).
/// `thickness` used to report 7e-15 there.
#[test]
fn thickness_ignores_folded_slivers_left_by_booleans() {
    let m = load_mesh(include_str!("data/thickness_fold.mesh"));
    m.validate().expect("the fixture is a valid closed mesh");
    // the evidence: a sliver of 1.8e-18 mm2 and its neighbour across an edge, coplanar, facing opposite ways
    let i = ix(&m);
    assert_eq!((i.normal(168), i.normal(169)), ([-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    assert!(m.tris[168].iter().filter(|v| m.tris[169].contains(v)).count() == 2, "they share an edge");
    let t = thickness(&i, &ThicknessOptions::default()).unwrap();
    assert!(t.slivers >= 3 && t.floor < 1e-9, "{t:?}");
    // the thinnest real wall: the sleeve, od 7 bore 3.2 (1.9 on the circle, less across facets)
    assert!(t.thickness > 1.8 && t.thickness < 1.95, "{t:?}");
    let fine = thickness(&i, &ThicknessOptions { spacing: Some(0.2), ..Default::default() }).unwrap();
    assert!(fine.thickness > 1.8 && fine.thickness <= t.thickness + 1e-9, "{fine:?}");
}

// ---------------------------------------------------------------- bodies, overhang by source

#[test]
fn bodies_are_counted_with_their_cavities() {
    // one box
    let one = bodies(&boxm([0.0; 3], [10.0; 3])).unwrap();
    assert_eq!(one.len(), 1);
    assert!(close(one[0].volume, 1000.0, 1e-9) && one[0].cavities == 0 && one[0].triangles == 12);
    // two boxes apart, the larger first
    let two = bodies(&concat(&boxm([0.0; 3], [10.0; 3]), &boxm([20.0, 0.0, 0.0], [25.0, 5.0, 5.0]))).unwrap();
    assert_eq!(two.len(), 2);
    assert!(close(two[0].volume, 1000.0, 1e-9) && close(two[1].volume, 125.0, 1e-9));
    assert_eq!(two[1].bounds, ([20.0, 0.0, 0.0], [25.0, 5.0, 5.0]));
    // a closed void belongs to the box around it; a loose block inside the void is a body of its own
    let hollow = diff(&boxm([0.0; 3], [10.0; 3]), &boxm([2.0; 3], [8.0; 3]));
    let h = bodies(&hollow).unwrap();
    assert_eq!(h.len(), 1);
    assert!(close(h[0].volume, 1000.0 - 216.0, 1e-9) && h[0].cavities == 1 && h[0].triangles == 24, "{h:?}");
    let rattle = bodies(&concat(&hollow, &boxm([4.0; 3], [6.0; 3]))).unwrap();
    assert_eq!(rattle.len(), 2);
    assert!(close(rattle[0].volume, 784.0, 1e-9) && rattle[0].cavities == 1 && close(rattle[1].volume, 8.0, 1e-9) && rattle[1].cavities == 0, "{rattle:?}");
    // a through hole is not a cavity
    let drilled = diff(&boxm([0.0; 3], [10.0; 3]), &boxm([4.0, 4.0, -1.0], [6.0, 6.0, 11.0]));
    let d = bodies(&drilled).unwrap();
    assert!(d.len() == 1 && d[0].cavities == 0);
    // not closed, or empty: unknown
    let mut open = boxm([0.0; 3], [1.0; 3]);
    open.tris.pop();
    open.src.pop();
    assert!(matches!(bodies(&open), Err(Unknown::Unsupported(_))));
    assert!(matches!(bodies(&Mesh::new()), Err(Unknown::Empty(_))));
}

#[test]
fn an_overhang_is_one_patch_whatever_statements_made_it() {
    // A T: the two undersides of the bar. Give the left one another source id, and split the
    // right one's faces between two ids: it stays one place, and each id has its share.
    let mut t = union(&boxm([-5.0, 0.0, 0.0], [5.0, 10.0, 20.0]), &boxm([-20.0, 0.0, 20.0], [20.0, 10.0, 30.0]));
    let down: Vec<usize> = (0..t.tris.len()).filter(|&i| { let p = t.tri(i); p.iter().all(|v| v[2] == 20.0) && p.iter().any(|v| v[0].abs() > 5.0) }).collect();
    for &i in &down {
        t.src[i] = if t.tri(i).iter().all(|v| v[0] <= 0.0) { 7 } else { 9 };
    }
    let o = overhang(&t, 45.0).unwrap();
    assert!(close(o.area, 300.0, 1e-9));
    assert_eq!(o.by_source.iter().map(|s| s.src).collect::<Vec<_>>().len(), 2);
    for s in &o.by_source {
        assert!((s.src == 7 || s.src == 9) && close(s.area, 150.0, 1e-9) && s.steepest_deg == 90.0 && s.regions == 1, "{s:?}");
        assert!(close(s.steepest_at[2], 20.0, 1e-12));
    }
    // one face of the right underside from yet another statement: still one place to look at
    let right: Vec<usize> = down.iter().copied().filter(|&i| t.src[i] == 9).collect();
    assert!(right.len() >= 2);
    t.src[right[0]] = 11;
    let o = overhang(&t, 45.0).unwrap();
    assert_eq!(o.region_count, 2);
    assert!(o.regions.iter().all(|r| close(r.area, 150.0, 1e-9)));
    assert_eq!(o.by_source.len(), 3);
    assert!(close(o.by_source.iter().map(|s| s.area).sum::<f64>(), 300.0, 1e-9));
    assert!(o.regions.iter().all(|r| close(r.mean_deg, 90.0, 1e-9)));
}

/// A 60 x 60 x 2 slab with a lofted frustum standing on it (one union). The seam leaves six
/// slivers; `thickness` used to report 0 there. The thinnest wall is the slab: 2 mm.
#[test]
fn thickness_of_a_slab_with_a_frustum_on_it_is_the_slab() {
    let m = load_mesh(include_str!("data/thickness_seam.mesh"));
    m.validate().expect("the fixture is a valid closed mesh");
    let t = thickness(&ix(&m), &ThicknessOptions::default()).unwrap();
    assert!(t.slivers >= 1, "{t:?}");
    assert!(close(t.thickness, 2.0, 1e-9), "{t:?}");
    assert!(close(thickness(&ix(&m), &ThicknessOptions { spacing: Some(0.2), ..Default::default() }).unwrap().thickness, 2.0, 1e-9));
}

/// A real wall is measured however thin it is: never skipped in favour of the next wall.
#[test]
fn thickness_of_a_very_thin_floor_is_the_floor() {
    for (l, floors) in [(100.0, &[1e-4, 5e-5, 3e-5, 1e-5, 2e-6][..]), (10000.0, &[1e-3, 2e-4][..]), (1.0, &[1e-6][..])] {
        for &t in floors {
            // a block with a pocket from the top that leaves a floor t thick
            let m = diff(&boxm([0.0; 3], [l, l, l]), &boxm([l / 4.0, l / 4.0, t], [3.0 * l / 4.0, 3.0 * l / 4.0, 2.0 * l]));
            let r = thickness(&ix(&m), &ThicknessOptions { spacing: Some(l / 200.0), ..Default::default() }).unwrap();
            assert!(close(r.thickness, t, 1e-9 * t.max(1e-6)), "L {l} floor {t}: {r:?}");
        }
    }
    // a fin 0.02 thick standing on a block
    let fin = union(&boxm([0.0; 3], [100.0, 100.0, 100.0]), &boxm([25.0, 0.0, 100.0], [25.02, 100.0, 105.0]));
    let r = thickness(&ix(&fin), &ThicknessOptions::default()).unwrap();
    assert!(close(r.thickness, 0.02, 1e-9), "{r:?}");
}

/// Adaptive sampling finds what sampling everything finds: a wedge-shaped wall between two
/// large faces is thinnest at its far end, away from every triangle's centre.
#[test]
fn thickness_of_a_tapering_wall_between_large_faces() {
    // a plate 200 x 100 whose thickness runs from 6 mm down to 1 mm along x (taper 1.43 degrees)
    let plate = extrude_xz(&[[0.0, 0.0], [200.0, 0.0], [200.0, 1.0], [0.0, 6.0]], 0.0, 100.0);
    let r = thickness(&ix(&plate), &ThicknessOptions { spacing: Some(0.5), ..Default::default() }).unwrap();
    assert!(r.thickness >= 1.0 && r.thickness < 1.0 + 0.5 * 0.03, "{r:?}");
    assert!(r.samples < 200_000, "far fewer samples than the 500 000 a full pass takes: {}", r.samples);
}

/// The place reported for an overlap is inside both solids, also when the centroid is not.
#[test]
fn overlap_point_is_inside_both_solids() {
    // a tube and a thicker tube around the same axis: their overlap is a ring, its centroid on the empty axis
    let (a, b) = (tube(48, 6.0, 5.0, 0.0, 10.0), tube(48, 5.5, 4.0, 2.0, 8.0));
    let o = overlap(&a, &b).unwrap();
    let c = o.centroid.unwrap();
    assert!(c[0].abs() < 1e-9 && c[1].abs() < 1e-9, "the centroid is on the axis: {c:?}");
    let at = o.at.unwrap();
    assert_eq!(ix(&a).locate(at), Location::Inside);
    assert_eq!(ix(&b).locate(at), Location::Inside);
    // a plain block overlap keeps its centroid
    let o = overlap(&boxm([0.0; 3], [10.0, 10.0, 10.0]), &boxm([8.0, 0.0, 0.0], [20.0, 10.0, 10.0])).unwrap();
    assert_eq!(o.at, o.centroid);
}
