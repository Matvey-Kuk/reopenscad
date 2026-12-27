mod common;
use common::*;
use reopenscad_analysis::*;
use reopenscad_geom::testkit::{self, transform, translate, Rng};
use reopenscad_geom::Mesh;
use std::f64::consts::{PI, TAU};

fn ix(m: &Mesh) -> MeshIndex {
    m.validate().expect("valid test mesh");
    MeshIndex::new(m)
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn go(part: &Mesh, others: &[&Mesh], v: [f64; 3]) -> Travel {
    let idx: Vec<MeshIndex> = others.iter().map(|m| ix(m)).collect();
    let refs: Vec<&MeshIndex> = idx.iter().collect();
    travel_path(&ix(part), &refs, &[v], &TravelOptions::default()).unwrap()
}

fn moved(m: &Mesh, pose: &Rigid) -> Mesh {
    let mut out = m.clone();
    for v in &mut out.verts {
        *v = pose.apply(*v);
    }
    out
}

#[test]
fn touching_boxes_slide_but_do_not_push() {
    let a = boxm([0.0; 3], [10.0; 3]);
    let b = boxm([10.0, 0.0, 0.0], [20.0, 10.0, 10.0]);
    // Along the shared face, in both in-plane directions and diagonally: unobstructed.
    for v in [[0.0, 25.0, 0.0], [0.0, 0.0, -25.0], [0.0, 7.0, 7.0], [0.0, -3.0, 0.5]] {
        let t = go(&a, &[&b], v);
        assert!(t.is_free(), "{v:?}: {t:?}");
        assert!(close(t.reached, t.requested, 1e-12));
    }
    // Away: free. Into it: blocked at once, without having overlapped.
    assert!(go(&a, &[&b], [-5.0, 0.0, 0.0]).is_free());
    let t = go(&a, &[&b], [5.0, 0.0, 0.0]);
    assert_eq!((t.reached, t.starts_overlapping), (0.0, false));
    let bl = t.blocker.unwrap();
    assert_eq!((bl.mesh, bl.point[0]), (0, 10.0));
    // Into it at a slant.
    assert_eq!(go(&a, &[&b], [1.0, 5.0, 0.0]).reached, 0.0);
    // Resting edge to edge and corner to corner.
    let e = boxm([10.0, 10.0, 0.0], [20.0, 20.0, 10.0]);
    assert!(go(&a, &[&e], [0.0, 30.0, 0.0]).is_free());
    assert!(go(&a, &[&e], [30.0, 0.0, 0.0]).is_free());
    assert_eq!(go(&a, &[&e], [5.0, 5.0, 0.0]).reached, 0.0);
}

#[test]
fn identical_cubes_meet_face_to_face() {
    // Every face pair is coplanar or parallel: no triangle ever crosses another properly.
    let a = boxm([0.0; 3], [10.0; 3]);
    let b = boxm([15.0, 0.0, 0.0], [25.0, 10.0, 10.0]);
    let t = go(&a, &[&b], [20.0, 0.0, 0.0]);
    assert_eq!(t.reached, 5.0);
    assert_eq!(t.method, TravelMethod::ExactLinear);
    assert_eq!(t.blocker.unwrap().point[0], 15.0);
    assert_eq!(t.pose.apply([0.0; 3]), [5.0, 0.0, 0.0]);
    // The same turned to an awkward angle, where coordinates carry rounding noise.
    let n = (0.09f64 + 0.25 + 0.64).sqrt();
    let r = testkit::rotation([0.3 / n, -0.5 / n, 0.8 / n], 0.7);
    let (ar, br) = (transform(&a, &r, [1.0, 2.0, 3.0]), transform(&b, &r, [1.0, 2.0, 3.0]));
    let dir = [r[0][0] * 20.0, r[1][0] * 20.0, r[2][0] * 20.0];
    let t = go(&ar, &[&br], dir);
    assert!(close(t.reached, 5.0, 1e-9), "{}", t.reached);
    // Sliding along the turned neighbour it touches is still free.
    let c = transform(&boxm([10.0, 0.0, 0.0], [20.0, 10.0, 10.0]), &r, [1.0, 2.0, 3.0]);
    let up = [r[0][2] * 30.0, r[1][2] * 30.0, r[2][2] * 30.0];
    assert!(go(&ar, &[&c], up).is_free());
}

#[test]
fn thin_obstacles_are_not_tunnelled() {
    let a = boxm([0.0; 3], [10.0; 3]);
    let foil = boxm([50.0, -5.0, -5.0], [50.0005, 15.0, 15.0]);
    let t = go(&a, &[&foil], [1000.0, 0.0, 0.0]);
    assert_eq!(t.reached, 40.0);
    // A needle crossing the path, hit by an edge.
    let needle = boxm([30.0, 4.0, -50.0], [30.001, 4.001, 50.0]);
    let t = go(&a, &[&foil, &needle], [1000.0, 0.0, 0.0]);
    assert_eq!(t.reached, 20.0);
    assert_eq!(t.blocker.unwrap().mesh, 1);
    // Passing 0.01 beside the needle is free up to the foil.
    let t = go(&translate(&a, [0.0, 4.011, 0.0]), &[&foil, &needle], [1000.0, 0.0, 0.0]);
    assert_eq!((t.reached, t.blocker.unwrap().mesh), (40.0, 0));
}

#[test]
fn lid_travels_exactly_its_insertion_depth() {
    let case = diff(&boxm([0.0; 3], [40.0, 30.0, 20.0]), &boxm([2.0, 2.0, 2.0], [38.0, 28.0, 21.0]));
    // With 0.2 clearance all round, 8 mm above the floor.
    let lid = boxm([2.2, 2.2, 10.0], [37.8, 27.8, 22.0]);
    let t = go(&lid, &[&case], [0.0, 0.0, -20.0]);
    assert_eq!(t.reached, 8.0);
    assert!(close(t.blocker.unwrap().point[2], 2.0, 1e-12));
    assert!(go(&lid, &[&case], [0.0, 0.0, 20.0]).is_free());
    // Sideways it has its clearance and no more.
    assert!(close(go(&lid, &[&case], [5.0, 0.0, 0.0]).reached, 0.2, 1e-12));
    // A sliding fit: the lid's sides coincide with the pocket's walls.
    let snug = boxm([2.0, 2.0, 10.0], [38.0, 28.0, 22.0]);
    let t = go(&snug, &[&case], [0.0, 0.0, -20.0]);
    assert_eq!(t.reached, 8.0);
    assert!(go(&snug, &[&case], [0.0, 0.0, 20.0]).is_free());
    assert_eq!(go(&snug, &[&case], [1.0, 0.0, 0.0]).reached, 0.0);
    // A flanged lid resting on the rim: cannot go down, lifts freely, cannot slide.
    let flanged = union(&boxm([2.2, 2.2, 15.0], [37.8, 27.8, 20.0]), &boxm([0.0, 0.0, 20.0], [40.0, 30.0, 22.0]));
    let t = go(&flanged, &[&case], [0.0, 0.0, -5.0]);
    assert_eq!((t.reached, t.starts_overlapping), (0.0, false));
    assert!(go(&flanged, &[&case], [0.0, 0.0, 25.0]).is_free());
    assert!(close(go(&flanged, &[&case], [0.0, 3.0, 0.0]).reached, 0.2, 1e-12));
    // Lift 5.5 (clear of the walls), then slide: free. Lift only 3, then slide: stopped by the wall.
    let (li, ci) = (ix(&flanged), ix(&case));
    let o = TravelOptions::default();
    let t = travel_path(&li, &[&ci], &[[0.0, 0.0, 5.5], [60.0, 0.0, 5.5]], &o).unwrap();
    assert!(t.is_free() && close(t.reached, 65.5, 1e-12));
    let t = travel_path(&li, &[&ci], &[[0.0, 0.0, 3.0], [60.0, 0.0, 3.0]], &o).unwrap();
    assert!(close(t.reached, 3.2, 1e-12), "{}", t.reached);
    assert!(close(t.pose.apply([0.0; 3])[0], 0.2, 1e-12));
    // Same answers on one thread.
    let one = travel_path(&li, &[&ci], &[[0.0, 0.0, 3.0], [60.0, 0.0, 3.0]], &TravelOptions { threads: 1, ..o }).unwrap();
    assert_eq!(one, t);
}

#[test]
fn starting_overlapped_or_nested_is_reported() {
    let a = boxm([0.0; 3], [10.0; 3]);
    let b = boxm([9.0, 1.0, 1.0], [20.0, 9.0, 9.0]);
    for v in [[5.0, 0.0, 0.0], [-5.0, 0.0, 0.0], [0.0, 5.0, 0.0]] {
        let t = go(&a, &[&b], v);
        assert_eq!((t.reached, t.starts_overlapping), (0.0, true), "{v:?}");
    }
    let inner = boxm([4.0; 3], [6.0; 3]);
    let t = go(&inner, &[&a], [1.0, 0.0, 0.0]);
    assert_eq!((t.reached, t.starts_overlapping), (0.0, true));
    let t = go(&a, &[&inner], [1.0, 0.0, 0.0]);
    assert_eq!((t.reached, t.starts_overlapping), (0.0, true));
    // No path and no obstacles.
    let t = travel_path(&ix(&a), &[], &[[0.0, 0.0, 9.0]], &TravelOptions::default()).unwrap();
    assert!(t.is_free() && t.reached == 9.0);
    let t = travel_path(&ix(&a), &[&ix(&translate(&b, [5.0, 0.0, 0.0]))], &[], &TravelOptions::default()).unwrap();
    assert!(t.is_free() && t.reached == 0.0);
}

/// Shared volume after moving `a` by `pose`.
fn shared(a: &Mesh, b: &Mesh, pose: &Rigid) -> f64 {
    overlap(&moved(a, pose), b).unwrap().volume
}

#[test]
fn straight_travel_agrees_with_the_boolean_kernel() {
    // The part stops where the exact intersection volume starts to grow, not before and not after.
    let mut rng = Rng::new(11);
    let (mut blocked, mut free) = (0, 0);
    for case in 0..60 {
        let (sa, sb) = (testkit::random_shape(&mut rng, 1), testkit::random_shape(&mut rng, 2));
        let a = testkit::random_pose(&mut rng, &sa, 0.2);
        let b = testkit::random_pose(&mut rng, &sb, 0.2);
        if a.validate().is_err() || b.validate().is_err() {
            continue;
        }
        let u = rng.unit();
        // Back off until the boxes are clearly apart, with some sideways offset.
        let side = [rng.range(-0.8, 0.8), rng.range(-0.8, 0.8), rng.range(-0.8, 0.8)];
        let a = translate(&a, [side[0] - 8.0 * u[0], side[1] - 8.0 * u[1], side[2] - 8.0 * u[2]]);
        let (ia, ib) = (MeshIndex::new(&a), MeshIndex::new(&b));
        if gap(&ia, &ib).unwrap().distance == 0.0 {
            continue;
        }
        let len = 16.0;
        let t = travel_path(&ia, &[&ib], &[[u[0] * len, u[1] * len, u[2] * len]], &TravelOptions::default()).unwrap();
        let at = |s: f64| Rigid::translation([u[0] * s, u[1] * s, u[2] * s]);
        if t.is_free() {
            free += 1;
            for k in 1..=16 {
                assert!(shared(&a, &b, &at(len * k as f64 / 16.0)) < 1e-9, "case {case}: free but overlapping");
            }
        } else {
            blocked += 1;
            let s = t.reached;
            assert!(s > 0.0 && s < len);
            assert!(shared(&a, &b, &at(s + 2e-3)) > 0.0, "case {case}: no overlap just after {s}");
            for k in 0..=8 {
                let v = shared(&a, &b, &at((s - 1e-9) * k as f64 / 8.0));
                assert!(v < 1e-12, "case {case}: overlap {v} before the stop at {s}");
            }
            // The contact point lies on both surfaces.
            let p = t.blocker.unwrap().point;
            assert!(ib.nearest(p).unwrap().distance < 1e-6, "case {case}");
            assert!(ia.transformed(&t.pose).nearest(p).unwrap().distance < 1e-6, "case {case}");
        }
    }
    assert!(blocked >= 15 && free >= 3, "blocked {blocked}, free {free}");
}

// ---------------------------------------------------------------- rotation

fn turn(part: &Mesh, others: &[&Mesh], origin: [f64; 3], axis: [f64; 3], deg: f64) -> Travel {
    let idx: Vec<MeshIndex> = others.iter().map(|m| ix(m)).collect();
    let refs: Vec<&MeshIndex> = idx.iter().collect();
    travel_rotate(&ix(part), &refs, origin, axis, deg, &TravelOptions::default()).unwrap()
}

#[test]
fn hinge_leaf_swings_until_its_corner_meets_the_base() {
    // Axis: y through the origin. The leaf's far lower corner (30, -1) comes down on z = -5.
    let leaf = boxm([1.0, 0.0, -1.0], [30.0, 10.0, 1.0]);
    let base = boxm([-10.0, -5.0, -8.0], [40.0, 15.0, -5.0]);
    let expect = ((5.0 / 901f64.sqrt()).asin() - (1.0f64).atan2(30.0)).to_degrees();
    let t = turn(&leaf, &[&base], [0.0; 3], [0.0, 1.0, 0.0], 110.0);
    assert!(close(t.reached, expect, 1e-7), "{} vs {}", t.reached, expect);
    assert_eq!((t.requested, t.method), (110.0, TravelMethod::ConservativeAdvancement));
    let p = t.blocker.unwrap().point;
    assert!(close(p[2], -5.0, 1e-5) && p[0] > 29.0, "{p:?}");
    // The pose puts that corner on the base.
    assert!(close(t.pose.apply([30.0, 0.0, -1.0])[2], -5.0, 1e-5));
    // The other way it swings up freely.
    let t = turn(&leaf, &[&base], [0.0; 3], [0.0, 1.0, 0.0], -110.0);
    assert!(t.is_free() && t.reached == 110.0);
    // Thin stop: a 0.5 micron foil in the same place is not skipped.
    let foil = boxm([-10.0, -5.0, -5.0005], [40.0, 15.0, -5.0]);
    let t = turn(&leaf, &[&foil], [0.0; 3], [0.0, 1.0, 0.0], 110.0);
    assert!(close(t.reached, expect, 1e-7));
}

#[test]
fn hinge_leaf_lands_flush_on_a_stop() {
    // The leaf's underside and the stop's top are both planes through the axis, 30 degrees
    // apart: every point of the two faces meets at the same instant.
    let leaf = boxm([2.0, 0.0, 0.0], [30.0, 10.0, 2.0]);
    let stop0 = boxm([2.0, 0.0, -5.0], [30.0, 10.0, 0.0]);
    let stop = moved(&stop0, &Rigid::rotation_about([0.0; 3], [0.0, 1.0, 0.0], 30f64.to_radians()));
    let t = turn(&leaf, &[&stop], [0.0; 3], [0.0, 1.0, 0.0], 90.0);
    assert!(close(t.reached, 30.0, 1e-5), "{}", t.reached);
    // Lying on the stop to begin with: it lifts off freely and cannot go further down.
    let resting = moved(&leaf, &Rigid::rotation_about([0.0; 3], [0.0, 1.0, 0.0], 30f64.to_radians()));
    assert!(turn(&resting, &[&stop], [0.0; 3], [0.0, 1.0, 0.0], -80.0).is_free());
    let t = turn(&resting, &[&stop], [0.0; 3], [0.0, 1.0, 0.0], 20.0);
    assert!(t.reached < 1e-5 && !t.is_free(), "{}", t.reached);
}

#[test]
fn hinge_with_a_pin_turns_in_its_clearance_until_the_leaf_meets_a_wall() {
    // Knuckle around a pin on the z axis; the leaf swings clockwise into a wall at y = -10.
    let leaf = union(&tube(32, 3.0, 1.6, 0.0, 10.0), &boxm([2.5, -1.0, 0.0], [30.0, 1.0, 10.0]));
    let pin = cyl(32, 1.5, -1.0, 11.0);
    let wall = boxm([-40.0, -14.0, -5.0], [40.0, -10.0, 15.0]);
    let expect = ((10.0 / 901f64.sqrt()).asin() - (1.0f64).atan2(30.0)).to_degrees();
    let t = turn(&leaf, &[&pin, &wall], [0.0; 3], [0.0, 0.0, 1.0], -120.0);
    assert!(close(t.reached, expect, 1e-7), "{} vs {}", t.reached, expect);
    assert_eq!(t.blocker.unwrap().mesh, 1);
    // Counter-clockwise there is no wall: the knuckle turns freely around the pin, sliding
    // between two cheeks it touches.
    let cheeks = union(&boxm([-5.0, -5.0, -2.0], [5.0, 5.0, 0.0]), &boxm([-5.0, -5.0, 10.0], [5.0, 5.0, 12.0]));
    let t = turn(&leaf, &[&pin, &wall, &cheeks], [0.0; 3], [0.0, 0.0, 1.0], 170.0);
    assert!(t.is_free(), "{t:?}");
    // A pin with no clearance at all: the faceted hole binds on the faceted pin almost at once.
    let tight = cyl(32, 1.6, -1.0, 11.0);
    let t = turn(&leaf, &[&tight], [0.0; 3], [0.0, 0.0, 1.0], 90.0);
    assert!(t.reached < 0.5, "{}", t.reached);
    // Same result on one thread.
    let (li, pi, wi) = (ix(&leaf), ix(&pin), ix(&wall));
    let a = travel_rotate(&li, &[&pi, &wi], [0.0; 3], [0.0, 0.0, 1.0], -120.0, &TravelOptions { threads: 1, ..Default::default() }).unwrap();
    let b = travel_rotate(&li, &[&pi, &wi], [0.0; 3], [0.0, 0.0, 1.0], -120.0, &TravelOptions { threads: 5, ..Default::default() }).unwrap();
    assert_eq!(a, b);
}

#[test]
fn rotation_agrees_with_the_boolean_kernel() {
    let mut rng = Rng::new(23);
    let (mut blocked, mut free) = (0, 0);
    for case in 0..40 {
        let (sa, sb) = (testkit::random_shape(&mut rng, 1), testkit::random_shape(&mut rng, 2));
        let a = testkit::random_pose(&mut rng, &sa, 0.2);
        let b = testkit::random_pose(&mut rng, &sb, 0.2);
        if a.validate().is_err() || b.validate().is_err() {
            continue;
        }
        // The part sits out on an arm and swings round towards the other.
        let arm = rng.range(2.5, 4.0);
        let a = translate(&a, [arm, rng.range(-0.5, 0.5), 0.0]);
        let b = translate(&b, [0.0, arm, rng.range(-0.5, 0.5)]);
        let (ia, ib) = (MeshIndex::new(&a), MeshIndex::new(&b));
        if gap(&ia, &ib).unwrap().distance == 0.0 {
            continue;
        }
        let origin = [0.0, 0.0, rng.range(-0.3, 0.3)];
        let t = travel_rotate(&ia, &[&ib], origin, [0.0, 0.0, 1.0], 180.0, &TravelOptions::default()).unwrap();
        let at = |deg: f64| Rigid::rotation_about(origin, [0.0, 0.0, 1.0], deg.to_radians());
        if t.is_free() {
            free += 1;
            for k in 1..=18 {
                assert!(shared(&a, &b, &at(10.0 * k as f64)) < 1e-9, "case {case}: free but overlapping");
            }
        } else {
            blocked += 1;
            let s = t.reached;
            assert!(shared(&a, &b, &at(s + 0.05)) > 0.0, "case {case}: no overlap just after {s}");
            for k in 0..=8 {
                let v = shared(&a, &b, &at((s - 1e-6) * k as f64 / 8.0));
                assert!(v < 1e-10, "case {case}: overlap {v} before the stop at {s}");
            }
        }
    }
    assert!(blocked >= 10, "blocked {blocked}, free {free}");
}

// ---------------------------------------------------------------- screw

/// A screw with a right-handed thread of pitch 2 on the z axis and a nut it fits with clearance.
fn screw_and_nut() -> (Mesh, Mesh) {
    let (pitch, seg) = (2.0, 24);
    // Thread from z = 1 to z = 11 (5 turns), core to z = 14, head from 14 to 16.
    let thread = helix_bar(2.8, 4.0, 0.6, 0.3, pitch, 0.5 * TAU, 5.5 * TAU, seg);
    let screw = union(&union(&cyl(seg, 3.0, -1.0, 14.0), &thread), &cyl(seg, 6.0, 14.0, 16.0));
    // The nut is a block from z = 0 to 4 with the same thread cut 0.2 larger all round.
    let c = 0.2;
    let cutter = union(&cyl(seg, 3.0 + c, -3.0, 9.0), &helix_bar(2.8, 4.0 + c, 0.6 + c, 0.3 + c, pitch, -1.5 * TAU, 4.0 * TAU, seg));
    let nut = diff(&boxm([-7.0, -7.0, 0.0], [7.0, 7.0, 4.0]), &cutter);
    (screw, nut)
}

#[test]
fn screw_turns_into_its_nut_until_the_head_seats() {
    let (screw, nut) = screw_and_nut();
    let (si, ni) = (ix(&screw), ix(&nut));
    assert!(gap(&si, &ni).unwrap().distance > 0.05, "the thread starts clear of the nut");
    let o = TravelOptions::default();
    // Down 20 mm at half a turn per mm (pitch 2): the head's underside (z = 14) meets the nut's
    // top (z = 4) after exactly 10 mm, five full turns.
    let t = travel_helix(&si, &[&ni], [0.0; 3], [0.0, 0.0, -20.0], 180.0, &o).unwrap();
    assert!(close(t.reached, 10.0, 1e-5), "{}", t.reached);
    assert!(close(t.blocker.unwrap().point[2], 4.0, 1e-5));
    assert!(close(t.pose.apply([0.0, 0.0, 14.0])[2], 4.0, 1e-5));
    // Pushed straight, without turning, the thread binds within its axial play.
    let t = travel_path(&si, &[&ni], &[[0.0, 0.0, -20.0]], &o).unwrap();
    assert!(t.reached > 0.05 && t.reached < 0.6, "{}", t.reached);
    // Turned the wrong way it binds too.
    let t = travel_helix(&si, &[&ni], [0.0; 3], [0.0, 0.0, -20.0], -180.0, &o).unwrap();
    assert!(t.reached < 0.6, "{}", t.reached);
    // Unscrewing: out through the top, free all the way.
    let t = travel_helix(&si, &[&ni], [0.0; 3], [0.0, 0.0, 12.0], 180.0, &o).unwrap();
    assert!(t.is_free() && t.reached == 12.0, "{t:?}");
    // With an off-axis centre the same motion jams.
    let t = travel_helix(&si, &[&ni], [1.0, 0.0, 0.0], [0.0, 0.0, -20.0], 180.0, &o).unwrap();
    assert!(t.reached < 1.0, "{}", t.reached);
}

#[test]
fn helix_without_turn_matches_the_straight_solver() {
    let case = diff(&boxm([0.0; 3], [40.0, 30.0, 20.0]), &boxm([2.0, 2.0, 2.0], [38.0, 28.0, 21.0]));
    let lid = boxm([2.0, 2.0, 10.0], [38.0, 28.0, 22.0]);
    let t = travel_helix(&ix(&lid), &[&ix(&case)], [0.0; 3], [0.0, 0.0, -20.0], 0.0, &TravelOptions::default()).unwrap();
    assert!(close(t.reached, 8.0, 2e-6), "{}", t.reached);
    let _ = PI;
}

#[test]
fn straight_travel_agrees_with_the_boolean_kernel_on_coincident_faces() {
    // Boxes and L-shapes on an integer grid moving along axes and diagonals: nearly every
    // contact is face on face, edge on edge or a slide along a coincident wall.
    let mut rng = Rng::new(5);
    let shape = |rng: &mut Rng| -> Mesh {
        let b = |rng: &mut Rng| {
            let lo = [rng.int(0, 5) as f64, rng.int(0, 5) as f64, rng.int(0, 5) as f64];
            let hi = [lo[0] + rng.int(1, 3) as f64, lo[1] + rng.int(1, 3) as f64, lo[2] + rng.int(1, 3) as f64];
            (lo, hi)
        };
        let (lo, hi) = b(rng);
        let first = boxm(lo, hi);
        if rng.below(2) == 0 {
            return first;
        }
        // A second box overlapping the first's corner region makes an L or a step.
        let lo2 = [lo[0], lo[1], lo[2]];
        let hi2 = [hi[0] + rng.int(1, 3) as f64, lo[1] + 1.0, lo[2] + 1.0];
        union(&first, &boxm(lo2, hi2))
    };
    let dirs: [[f64; 3]; 9] =
        [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [1.0, 1.0, 0.0], [1.0, 0.0, -1.0], [0.0, -1.0, 1.0], [1.0, 1.0, 1.0], [-1.0, 1.0, -1.0]];
    let (mut blocked, mut free, mut flush) = (0, 0, 0);
    for case in 0..300 {
        let d = dirs[rng.below(9) as usize];
        let a0 = shape(&mut rng);
        let b = shape(&mut rng);
        let side = [rng.int(-1, 1) as f64, rng.int(-1, 1) as f64, rng.int(-1, 1) as f64];
        let a = translate(&a0, [side[0] - 12.0 * d[0], side[1] - 12.0 * d[1], side[2] - 12.0 * d[2]]);
        if overlap(&a, &b).unwrap().volume > 0.0 {
            continue;
        }
        // For level motion, a floor exactly under the part: it slides on it all the way.
        let mut others = vec![b];
        if d[2] == 0.0 {
            let z = a.bounds().unwrap().0[2];
            others.push(boxm([-40.0, -40.0, z - 1.0], [40.0, 40.0, z]));
            flush += 1;
        }
        let ia = MeshIndex::new(&a);
        let idx: Vec<MeshIndex> = others.iter().map(MeshIndex::new).collect();
        let refs: Vec<&MeshIndex> = idx.iter().collect();
        let v = [24.0 * d[0], 24.0 * d[1], 24.0 * d[2]];
        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let t = travel_path(&ia, &refs, &[v], &TravelOptions::default()).unwrap();
        let at = |s: f64| Rigid::translation([v[0] * s / len, v[1] * s / len, v[2] * s / len]);
        let vol = |s: f64| others.iter().map(|o| shared(&a, o, &at(s))).fold(0.0, f64::max);
        if t.is_free() {
            free += 1;
            for k in 1..=96 {
                let x = vol(len * k as f64 / 96.0);
                assert!(x < 1e-9, "case {case} dir {d:?}: free but overlapping by {x}");
            }
        } else {
            blocked += 1;
            let s = t.reached;
            assert_eq!(t.blocker.unwrap().mesh, 0, "case {case}: the floor never blocks");
            assert!(vol(s + 0.01) > 1e-9, "case {case} dir {d:?}: no overlap just after {s}");
            for k in 0..=24 {
                let x = vol(s * k as f64 / 24.0);
                assert!(x < 1e-9, "case {case} dir {d:?}: overlap {x} before the stop at {s}");
            }
        }
    }
    assert!(blocked >= 40 && free >= 10 && flush >= 20, "blocked {blocked}, free {free}, sliding on a floor {flush}");
}

/// The fast screw solver (pairs are dismissed by what a screw motion keeps, the rest examined
/// only in their windows) against the plain one, on blocks screwed about random axes into
/// random blocks, and on the threaded pair.
#[test]
fn screw_travel_agrees_with_the_plain_solver() {
    let o = TravelOptions::default();
    let mut rng = Rng::new(17);
    let mut f = |lo: f64, hi: f64| lo + (hi - lo) * rng.f();
    let (mut hits, mut free) = (0, 0);
    for case in 0..40 {
        let part = translate(&boxm([0.0; 3], [f(2.0, 8.0), f(2.0, 8.0), f(2.0, 8.0)]), [f(-6.0, 6.0), f(-6.0, 6.0), f(-6.0, 6.0)]);
        let mut walls = Vec::new();
        for _ in 0..3 {
            let lo = [f(-25.0, 15.0), f(-25.0, 15.0), f(-25.0, 15.0)];
            walls.push(boxm(lo, [lo[0] + f(1.0, 10.0), lo[1] + f(1.0, 10.0), lo[2] + f(1.0, 10.0)]));
        }
        let wi: Vec<MeshIndex> = walls.iter().map(ix).collect();
        let refs: Vec<&MeshIndex> = wi.iter().collect();
        let origin = [f(-3.0, 3.0), f(-3.0, 3.0), f(-3.0, 3.0)];
        let v = [f(-1.0, 1.0), f(-1.0, 1.0), f(-1.0, 1.0)];
        let len = f(5.0, 30.0) / (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-3);
        let vector = [v[0] * len, v[1] * len, v[2] * len];
        let turn = if case % 5 == 0 { f(200.0, 720.0) } else { f(-60.0, 60.0) };
        let pi = ix(&part);
        let (a, b) = (travel_helix(&pi, &refs, origin, vector, turn, &o), travel_helix_reference(&pi, &refs, origin, vector, turn, &o));
        match (a, b) {
            (Ok(a), Ok(b)) => {
                assert!(close(a.reached, b.reached, 1e-6), "case {case}: {} vs {}", a.reached, b.reached);
                assert_eq!(a.is_free(), b.is_free(), "case {case}");
                assert_eq!(a.starts_overlapping, b.starts_overlapping, "case {case}");
                if a.is_free() {
                    free += 1;
                } else {
                    hits += 1;
                }
            }
            (a, b) => assert_eq!(a.is_err(), b.is_err(), "case {case}"),
        }
    }
    assert!(hits >= 8 && free >= 4, "{hits} hits, {free} free");

    let (screw, nut) = screw_and_nut();
    let (si, ni) = (ix(&screw), ix(&nut));
    for (vector, turn) in [([0.0, 0.0, -20.0], 180.0), ([0.0, 0.0, -20.0], -180.0), ([0.0, 0.0, 12.0], 180.0), ([0.0, 0.0, -20.0], 170.0), ([0.0, 0.0, 6.0], 200.0)] {
        let a = travel_helix(&si, &[&ni], [0.0; 3], vector, turn, &o).unwrap();
        let b = travel_helix_reference(&si, &[&ni], [0.0; 3], vector, turn, &o).unwrap();
        assert!(close(a.reached, b.reached, 1e-6) && a.is_free() == b.is_free(), "{vector:?} turn {turn}: {} vs {}", a.reached, b.reached);
    }
}
