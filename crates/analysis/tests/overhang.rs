//! What a printer manages without supports is not counted: bridges, roofs of small holes,
//! specks. Small exact cases.

mod common;
use common::*;
use reopenscad_analysis::*;
use reopenscad_geom::testkit::{self, transform};
use reopenscad_geom::Mesh;
use std::f64::consts::PI;

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

/// (counted with the usual limits, counted with none, what was left out)
fn both(m: &Mesh) -> (f64, f64, Excused) {
    m.validate().expect("valid test mesh");
    let o = overhang(m, 45.0).unwrap();
    let strict = overhang_with(m, &Limits::strict(45.0)).unwrap();
    assert_eq!(strict.excused, Excused::default());
    assert!(close(o.area + o.excused.area(), strict.area, 1e-9), "{} + {} != {}", o.area, o.excused.area(), strict.area);
    (o.area, strict.area, o.excused)
}

/// Two posts 5 mm thick and a beam over them, `span` apart, 8 mm deep.
fn portal(span: f64) -> Mesh {
    diff(&boxm([0.0, 0.0, 0.0], [span + 10.0, 8.0, 15.0]), &boxm([5.0, -1.0, -1.0], [span + 5.0, 9.0, 10.0]))
}

/// A block with a round hole of diameter `d` through it along y, its axis level.
fn drilled(d: f64, n: usize) -> Mesh {
    let hole = transform(&cyl(n, d / 2.0, -1.0, 11.0), &testkit::rotation([1.0, 0.0, 0.0], -PI / 2.0), [0.0, 0.0, 20.0]);
    diff(&boxm([-20.0, 0.0, 0.0], [20.0, 10.0, 40.0]), &hole)
}

#[test]
fn a_bridge_up_to_the_limit_is_not_counted() {
    // 10 mm between the posts: a bridge, at exactly the limit
    let (counted, all, x) = both(&portal(10.0));
    assert!(close(all, 80.0, 1e-9) && counted == 0.0, "{counted} {all}");
    assert_eq!((x.bridges, x.holes, x.specks), (1, 0, 0));
    assert!(close(x.longest_bridge, 10.0, 1e-9) && close(x.bridge_area, 80.0, 1e-9), "{x:?}");
    // 60 mm: no printer spans that
    let (counted, all, x) = both(&portal(60.0));
    assert!(close(all, 480.0, 1e-9) && close(counted, 480.0, 1e-9), "{counted} {all}");
    assert_eq!(x, Excused::default());
    let o = overhang(&portal(60.0), 45.0).unwrap();
    assert_eq!((o.region_count, o.regions[0].steepest_deg, o.regions[0].height), (1, 90.0, 10.0));
    // a longer limit takes it, a shorter one refuses the 10 mm
    assert_eq!(overhang_with(&portal(60.0), &Limits { bridge: 60.0, ..Limits::new(45.0) }).unwrap().area, 0.0);
    assert!(close(overhang_with(&portal(10.0), &Limits { bridge: 9.9, ..Limits::new(45.0) }).unwrap().area, 80.0, 1e-9));
    // turned about z by an awkward angle it is the same bridge
    let turned = transform(&portal(10.0), &testkit::rotation([0.0, 0.0, 1.0], 0.3), [3.0, 4.0, 5.0]);
    let o = overhang(&turned, 45.0).unwrap();
    assert!(o.area == 0.0 && o.excused.bridges == 1 && close(o.excused.longest_bridge, 10.0, 1e-9), "{:?}", o.excused);
}

#[test]
fn a_ceiling_held_all_round_is_bridged_the_short_way() {
    // a pocket 60 x 8 open to the bed: lines 8 mm long close it
    let m = diff(&boxm([0.0, 0.0, 0.0], [70.0, 18.0, 15.0]), &boxm([5.0, 5.0, -1.0], [65.0, 13.0, 10.0]));
    let (counted, all, x) = both(&m);
    assert!(close(all, 480.0, 1e-9) && counted == 0.0);
    assert!(x.bridges == 1 && close(x.longest_bridge, 8.0, 1e-9), "{x:?}");
    // 60 x 30: too wide either way
    let m = diff(&boxm([0.0, 0.0, 0.0], [70.0, 40.0, 15.0]), &boxm([5.0, 5.0, -1.0], [65.0, 35.0, 10.0]));
    let (counted, all, _) = both(&m);
    assert!(close(all, 1800.0, 1e-9) && close(counted, 1800.0, 1e-9));
}

#[test]
fn a_shelf_is_no_bridge() {
    // 10 mm out of a wall: held on one side only, however short
    let shelf = union(&boxm([0.0, 0.0, 0.0], [5.0, 20.0, 30.0]), &boxm([5.0, 0.0, 20.0], [15.0, 20.0, 25.0]));
    let (counted, all, x) = both(&shelf);
    assert!(close(all, 200.0, 1e-9) && close(counted, 200.0, 1e-9), "{counted} {all}");
    assert_eq!(x, Excused::default());
    // 2 mm out of the wall: still a shelf
    let lip = union(&boxm([0.0, 0.0, 0.0], [5.0, 20.0, 30.0]), &boxm([5.0, 0.0, 20.0], [7.0, 20.0, 25.0]));
    assert!(close(both(&lip).0, 40.0, 1e-9));
    // a shelf between two side walls, open at the front: lines run from wall to wall
    let held = union(&shelf, &union(&boxm([5.0, 0.0, 0.0], [15.0, 6.0, 30.0]), &boxm([5.0, 14.0, 0.0], [15.0, 20.0, 30.0])));
    let (counted, all, x) = both(&held);
    assert!(close(all, 80.0, 1e-9) && counted == 0.0, "{counted} {all}");
    assert!(x.bridges == 1 && close(x.longest_bridge, 8.0, 1e-9), "{x:?}");
}

#[test]
fn a_bridge_must_rest_on_something_that_stands() {
    // a beam out of a wall with a post hanging from its end: the ceiling between wall and post
    // is 7 mm long and held on both sides, but the post hangs in the air
    let wall = boxm([0.0, 0.0, 0.0], [5.0, 8.0, 30.0]);
    let beam = boxm([5.0, 0.0, 25.0], [17.0, 8.0, 30.0]);
    let hanging = union(&union(&wall, &beam), &boxm([12.0, 0.0, 15.0], [17.0, 8.0, 25.0]));
    let (counted, all, x) = both(&hanging);
    assert!(close(all, 56.0 + 40.0, 1e-9) && close(counted, all, 1e-9), "{counted} {all}");
    assert_eq!(x, Excused::default());
    // the same with the post down to the bed
    let standing = union(&union(&wall, &beam), &boxm([12.0, 0.0, 0.0], [17.0, 8.0, 25.0]));
    let (counted, all, x) = both(&standing);
    assert!(close(all, 56.0, 1e-9) && counted == 0.0 && x.bridges == 1, "{counted} {all} {x:?}");
    // a post that rests on a short bridge of its own stands too
    let on_bridge = union(&hanging, &union(&boxm([10.0, 0.0, 0.0], [12.0, 8.0, 17.0]), &boxm([17.0, 0.0, 0.0], [19.0, 8.0, 17.0])));
    let (counted, _, x) = both(&on_bridge);
    assert!(counted == 0.0 && x.bridges >= 2, "{counted} {x:?}");
}

#[test]
fn the_roof_of_a_small_hole_is_not_counted() {
    // 4 mm: the printer closes it
    let (counted, all, x) = both(&drilled(4.0, 32));
    assert!(all > 20.0 && counted == 0.0, "{counted} {all}");
    assert_eq!((x.bridges, x.holes, x.specks), (0, 1, 0));
    assert!(x.widest_hole > 3.5 && x.widest_hole < 4.5 && close(x.hole_area, all, 1e-9), "{x:?}");
    // 20 mm: its roof is 14 mm wide
    let (counted, all, x) = both(&drilled(20.0, 64));
    assert!(all > 140.0 && close(counted, all, 1e-9), "{counted} {all}");
    assert_eq!(x, Excused::default());
    let o = overhang(&drilled(20.0, 64), 45.0).unwrap();
    assert!(o.region_count == 1 && close(o.regions[0].centroid[0], 0.0, 1e-6) && o.regions[0].height > 26.5 && o.regions[0].height < 27.5, "{:?}", o.regions[0]);
    // told to take holes up to 25 mm, it does
    assert_eq!(overhang_with(&drilled(20.0, 64), &Limits { hole: 25.0, ..Limits::new(45.0) }).unwrap().area, 0.0);
    // a hole that ends in the block is held at its end too
    let blind = transform(&cyl(32, 2.0, -1.0, 6.0), &testkit::rotation([1.0, 0.0, 0.0], -PI / 2.0), [0.0, 0.0, 20.0]);
    let (counted, all, x) = both(&diff(&boxm([-20.0, 0.0, 0.0], [20.0, 10.0, 40.0]), &blind));
    assert!(all > 10.0 && counted == 0.0 && x.holes == 1, "{counted} {all} {x:?}");
    // an upright hole has no roof at all
    let (counted, all, _) = both(&diff(&boxm([-20.0, -20.0, 0.0], [20.0, 20.0, 10.0]), &cyl(32, 10.0, -1.0, 11.0)));
    assert_eq!((counted, all), (0.0, 0.0));
}

#[test]
fn a_face_just_past_the_angle_is_counted() {
    // a wall that leans out 46 degrees from the bed, and one at 44
    let lean = |deg: f64| {
        let out = 10.0 * (deg * PI / 180.0).tan();
        extrude_xz(&[[0.0, 0.0], [10.0, 0.0], [10.0 + out, 10.0], [10.0 + out, 20.0], [0.0, 20.0]], 0.0, 30.0)
    };
    let (counted, all, x) = both(&lean(46.0));
    let face = 30.0 * 10.0 / (46.0 * PI / 180.0).cos();
    assert!(close(all, face, 1e-9) && close(counted, face, 1e-9), "{counted} {all} {face}");
    assert_eq!(x, Excused::default());
    let o = overhang(&lean(46.0), 45.0).unwrap();
    assert!(close(o.regions[0].steepest_deg, 46.0, 1e-9));
    assert_eq!(both(&lean(44.0)).1, 0.0);
}

#[test]
fn a_speck_is_smaller_than_a_printed_line_and_held() {
    let block = boxm([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    // a nub 0.2 mm out of a wall: a line laid over it rests on the layer below
    let (counted, all, x) = both(&union(&block, &boxm([10.0, 4.9, 5.0], [10.2, 5.1, 5.2])));
    assert!(close(all, 0.04, 1e-12) && counted == 0.0, "{counted} {all}");
    assert!((x.bridges, x.holes, x.specks) == (0, 0, 1) && close(x.speck_area, 0.04, 1e-12), "{x:?}");
    // a lip 0.2 mm out along the whole wall is a real hanging edge
    let (counted, all, x) = both(&union(&block, &boxm([10.0, 0.0, 5.0], [10.2, 10.0, 5.2])));
    assert!(close(all, 2.0, 1e-9) && close(counted, 2.0, 1e-9) && x == Excused::default(), "{counted} {all} {x:?}");
    // the end of a 0.2 mm pin that hangs from a beam is held by nothing
    let t = union(&boxm([-5.0, 0.0, 0.0], [5.0, 10.0, 20.0]), &boxm([-20.0, 0.0, 20.0], [20.0, 10.0, 30.0]));
    let (counted, all, x) = both(&union(&t, &boxm([12.0, 4.9, 19.0], [12.2, 5.1, 20.0])));
    assert!(close(all, 300.0, 1e-9) && close(counted, 300.0, 1e-9) && x == Excused::default(), "{counted} {all} {x:?}");
}

#[test]
fn a_narrow_groove_is_bridged_across_and_a_counterbore_is_not() {
    // a ring groove 2 mm wide, open to the bed: every point of its roof is 2 mm from wall to wall
    let block = boxm([-20.0, -20.0, 0.0], [20.0, 20.0, 10.0]);
    let (counted, all, x) = both(&diff(&block, &tube(64, 12.0, 10.0, -1.0, 5.0)));
    assert!(all > 130.0 && counted == 0.0, "{counted} {all}");
    assert!(x.bridges == 1 && x.longest_bridge > 1.9 && x.longest_bridge < 2.2, "{x:?}");
    // 12 mm wide: too far
    let (counted, all, x) = both(&diff(&block, &tube(64, 18.0, 6.0, -1.0, 5.0)));
    assert!(close(counted, all, 1e-9) && all > 800.0 && x == Excused::default(), "{counted} {all} {x:?}");
    // a counterbore from below round a hole that goes on up: the step ends in the air at the hole
    let bore = union(&cyl(32, 6.0, -1.0, 5.0), &cyl(32, 4.0, 4.0, 11.0));
    let (counted, all, x) = both(&diff(&block, &bore));
    assert!(close(counted, all, 1e-9) && all > 55.0 && x == Excused::default(), "{counted} {all} {x:?}");
}
