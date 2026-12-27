mod common;
use common::*;
use reopenscad_shapes::*;
use std::f64::consts::PI;

const SRC: u32 = 5;

fn plate_with_hole(t: &Tess) -> Shape2D {
    let mut contours = square(&SquareParams::new([20.0, 20.0]).center(true), t).unwrap().contours().to_vec();
    contours.push(square(&SquareParams::new([6.0, 6.0]).center(true), t).unwrap().contours()[0].clone());
    Shape2D::new(contours).unwrap()
}

#[test]
fn plain_extrusion() {
    let t = Tess::default();
    let sq = square(&SquareParams::new([4.0, 3.0]), &t).unwrap();
    let m = linear_extrude(&sq, &LinearExtrudeParams::new(5.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!(s.volume, 60.0);
    assert_eq!((s.verts, s.tris), (8, 12));
    assert_eq!((s.min, s.max), ([0.0; 3], [4.0, 3.0, 5.0]));
    let m = linear_extrude(&sq, &LinearExtrudeParams::new(5.0).center(true), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.min[2], s.max[2]), (-2.5, 2.5));

    let plate = plate_with_hole(&t);
    let m = linear_extrude(&plate, &LinearExtrudeParams::new(2.0), &t, SRC).unwrap();
    close(valid(&m, SRC).volume, (400.0 - 36.0) * 2.0, 1e-12);

    let c = circle(5.0, &t).unwrap();
    let m = linear_extrude(&c, &LinearExtrudeParams::new(10.0), &t, SRC).unwrap();
    under(valid(&m, SRC).volume, PI * 250.0, 2.0 * t.fe / 5.0);

    // errors
    let e = linear_extrude(&sq, &LinearExtrudeParams::new(0.0), &t, SRC).unwrap_err();
    assert!(e.message.contains("h must be greater than 0"), "{e}");
    assert!(linear_extrude(&sq, &LinearExtrudeParams::new(-3.0), &t, SRC).is_err());
    assert!(linear_extrude(&sq, &LinearExtrudeParams::new(f64::NAN), &t, SRC).is_err());
    assert!(linear_extrude(&Shape2D::default(), &LinearExtrudeParams::new(1.0), &t, SRC).is_err());
}

#[test]
fn rim_chamfer() {
    let t = Tess::default();
    let (a, h, c) = (10.0f64, 6.0f64, 1.0f64);
    let sq = square(&SquareParams::new([a, a]), &t).unwrap();
    let frustum = |a: f64, c: f64| (a.powi(3) - (a - 2.0 * c).powi(3)) / 6.0;
    // top only
    let m = linear_extrude(&sq, &LinearExtrudeParams::new(h).chamfer(0.0, c), &t, SRC).unwrap();
    close(valid(&m, SRC).volume, a * a * (h - c) + frustum(a, c), 1e-12);
    // both, different sizes
    let m = linear_extrude(&sq, &LinearExtrudeParams::new(h).chamfer(2.0, c), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    close(s.volume, a * a * (h - 3.0) + frustum(a, c) + frustum(a, 2.0), 1e-12);
    assert_eq!((s.min, s.max), ([0.0; 3], [a, a, h]));
    // chamfers use the whole height
    let m = linear_extrude(&sq, &LinearExtrudeParams::new(h).chamfer(3.0, 3.0), &t, SRC).unwrap();
    close(valid(&m, SRC).volume, 2.0 * frustum(a, 3.0), 1e-12);
    // negative chamfer flares outward
    let m = linear_extrude(&sq, &LinearExtrudeParams::new(h).chamfer(-1.0, 0.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    close(s.volume, a * a * (h - 1.0) + ((a + 2.0).powi(3) - a.powi(3)) / 6.0, 1e-12);
    assert_eq!(s.min, [-1.0, -1.0, 0.0]);

    // with a hole: the hole gets a countersink (inside rim is treated too)
    let plate = plate_with_hole(&t);
    let m = linear_extrude(&plate, &LinearExtrudeParams::new(4.0).chamfer(1.0, 1.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    let rim = |c: f64| ((20.0f64).powi(3) - (20.0 - 2.0 * c).powi(3)) / 6.0 - ((6.0 + 2.0 * c).powi(3) - (6.0f64).powi(3)) / 6.0;
    close(s.volume, (400.0 - 36.0) * 2.0 + 2.0 * rim(1.0), 1e-12);

    // inside corner (L shape)
    let l = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [4.0, 4.0], [4.0, 10.0], [0.0, 10.0]], None).unwrap();
    let m = linear_extrude(&l, &LinearExtrudeParams::new(3.0).chamfer(0.5, 0.5), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    // area(d) = 64 - 40 d + 4 d^2 for a mitred inset of this L (perimeter 40)
    let cut = |c: f64| 64.0 * c - 20.0 * c * c + 4.0 / 3.0 * c * c * c;
    close(s.volume, 64.0 * 2.0 + 2.0 * cut(0.5), 1e-12);

    // limits are errors, with a reason
    let e = linear_extrude(&sq, &LinearExtrudeParams::new(h).chamfer(4.0, 3.0), &t, SRC).unwrap_err();
    assert!(e.message.contains("does not fit"), "{e}");
    // A chamfer that changes the outline's topology is built from true
    // offsets. Chamfer of half the width: a pyramid, cut flat a quarter of
    // the chamfer below its tip.
    let m = linear_extrude(&sq, &LinearExtrudeParams::new(20.0).chamfer(5.0, 0.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    let exact = 100.0 * 15.0 + 100.0 * 5.0 / 3.0;
    assert!(s.volume <= exact + 1e-9 && s.volume > exact - 2.7, "{}", s.volume);
    assert_eq!((s.min, s.max), ([0.0, 0.0, 1.25], [10.0, 10.0, 20.0]));
    // L with arms 4 wide, chamfer 2: the arms end in a ridge
    let m = linear_extrude(&l, &LinearExtrudeParams::new(20.0).chamfer(0.0, 2.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert!(s.volume < 64.0 * 20.0 && s.volume > 64.0 * 18.0 + 64.0 * 2.0 * 0.4, "{}", s.volume);
    assert!(s.max[2] == 19.5, "{:?}", s.max);
    // chamfer larger than the corner radius of the outline
    let rounded = square(&SquareParams::new([20.0, 20.0]).r(1.0), &t).unwrap();
    let m = linear_extrude(&rounded, &LinearExtrudeParams::new(20.0).chamfer(1.5, 0.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    let full = rounded.area() * 20.0;
    let cut = 80.0 * 1.5 * 1.5 / 2.0;
    assert!(s.volume < full - cut * 0.9 && s.volume > full - cut * 1.1, "{} {}", s.volume, full - cut);
    linear_extrude(&rounded, &LinearExtrudeParams::new(20.0).chamfer(0.8, 0.8), &t, SRC).unwrap();
    let mut p = LinearExtrudeParams::new(h).chamfer(1.0, 0.0);
    p.fillet = [1.0, 0.0];
    assert!(linear_extrude(&sq, &p, &t, SRC).unwrap_err().message.contains("only one"));
}

#[test]
fn rim_fillet() {
    let t = Tess::default();
    let (a, h, r) = (10.0f64, 6.0f64, 2.0f64);
    let sq = square(&SquareParams::new([a, a]), &t).unwrap();
    let m = linear_extrude(&sq, &LinearExtrudeParams::new(h).fillet(0.0, r), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    // exact: integrate (a - 2 d(z))^2 over the quarter circle d = r - sqrt(r^2 - z^2)
    let steps = 200_000;
    let mut rim = 0.0;
    for i in 0..steps {
        let z = (i as f64 + 0.5) / steps as f64 * r;
        let d = r - (r * r - z * z).sqrt();
        rim += (a - 2.0 * d).powi(2) * r / steps as f64;
    }
    let want = a * a * (h - r) + rim;
    assert!(s.volume <= want && s.volume >= want - 4.0 * a * (PI / 2.0 * r) * t.fe, "{} vs {want}", s.volume);
    assert_eq!((s.min, s.max), ([0.0; 3], [a, a, h]));

    // both rims, on a shape with a hole and rounded corners; fillet below the corner radius
    let mut contours = square(&SquareParams::new([30.0, 20.0]).r(4.0).center(true), &t).unwrap().contours().to_vec();
    contours.push(circle(3.0, &t).unwrap().contours()[0].clone());
    let shape = Shape2D::new(contours).unwrap();
    let m = linear_extrude(&shape, &LinearExtrudeParams::new(8.0).fillet(1.5, 2.5), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    let full = shape.area() * 8.0;
    assert!(s.volume < full && s.volume > full * 0.93);
    // fillets use the whole height
    let m = linear_extrude(&sq, &LinearExtrudeParams::new(4.0).fillet(2.0, 2.0), &t, SRC).unwrap();
    valid(&m, SRC);
    // fillet as large as the corner radius: clear error
    // fillet larger than the corner radius of the outline
    let m = linear_extrude(&shape, &LinearExtrudeParams::new(20.0).fillet(0.0, 4.5), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert!(s.volume < shape.area() * 20.0 && s.volume > shape.area() * 18.5);
    assert!(linear_extrude(&sq, &LinearExtrudeParams::new(h).fillet(-1.0, 0.0), &t, SRC).is_err());
    assert!(linear_extrude(&sq, &LinearExtrudeParams::new(3.0).fillet(2.0, 2.0), &t, SRC).is_err());
}

#[test]
fn twist_and_scale() {
    let t = Tess::default();
    let sq = square(&SquareParams::new([10.0, 10.0]).center(true), &t).unwrap();
    // pyramid
    let m = linear_extrude(&sq, &LinearExtrudeParams::new(9.0).scale([0.0, 0.0]), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.verts, s.tris), (5, 6));
    close(s.volume, 300.0, 1e-12);
    // frustum
    let m = linear_extrude(&sq, &LinearExtrudeParams::new(9.0).scale([0.5, 0.5]), &t, SRC).unwrap();
    close(valid(&m, SRC).volume, 3.0 * (100.0 + 25.0 + 50.0), 1e-12);
    // different x and y scale
    let m = linear_extrude(&sq, &LinearExtrudeParams::new(9.0).scale([2.0, 0.5]), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    // area(t) = 100 (1 + t)(1 - t/2); integral over t in 0..1 = 100 (1 + 1/4 - 1/6)
    assert!((s.volume - 900.0 * (1.0 + 0.25 - 1.0 / 6.0)).abs() <= s.area * t.fe);
    assert!(linear_extrude(&sq, &LinearExtrudeParams::new(9.0).scale([0.0, 1.0]), &t, SRC).is_err());
    assert!(linear_extrude(&sq, &LinearExtrudeParams::new(9.0).scale([-1.0, 1.0]), &t, SRC).is_err());
    let plate = plate_with_hole(&t);
    assert!(linear_extrude(&plate, &LinearExtrudeParams::new(9.0).scale([0.0, 0.0]), &t, SRC).is_err());

    // twist: volume of a twisted prism is area * h in the limit; facets lose a little
    for twist in [30.0, -90.0, 360.0, 720.0] {
        let m = linear_extrude(&sq, &LinearExtrudeParams::new(20.0).twist(twist), &t, SRC).unwrap();
        let s = valid(&m, SRC);
        // walls stay within fe of the true surface
        assert!((s.volume - 2000.0).abs() <= 800.0 * t.fe, "twist {twist}: {}", s.volume);
        assert_eq!((s.min[2], s.max[2]), (0.0, 20.0));
    }
    // positive twist turns clockwise seen from above (OpenSCAD convention)
    let m = linear_extrude(&sq, &LinearExtrudeParams::new(20.0).twist(45.0), &t, SRC).unwrap();
    let top: Vec<_> = m.verts.iter().filter(|v| v[2] == 20.0).collect();
    assert!(top.iter().any(|v| (v[0] - 50f64.sqrt()).abs() < 1e-9 && v[1].abs() < 1e-9));
    // twist with holes, chamfers and scale together
    let mut p = LinearExtrudeParams::new(12.0).twist(120.0).scale([0.6, 0.6]).chamfer(0.5, 0.5);
    p.slices = Some(24);
    let m = linear_extrude(&plate, &p, &t, SRC).unwrap();
    valid(&m, SRC);
}

#[test]
fn rotate_extrude_full() {
    let t = Tess::default();
    // ring with rectangular section = tube
    let sec = polygon(&[[8.0, 0.0], [10.0, 0.0], [10.0, 5.0], [8.0, 5.0]], None).unwrap();
    let m = rotate_extrude(&sec, &RotateExtrudeParams::default(), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    let n = t.segments(10.0);
    close(s.volume, (ngon_area(10.0, n) - ngon_area(8.0, n)) * 5.0, 1e-12);
    assert_eq!((s.min, s.max), ([-10.0, -10.0, 0.0], [10.0, 10.0, 5.0]));

    // profile on the axis: cone, with a fan at the tip and a fan cap
    let tri = polygon(&[[0.0, 0.0], [6.0, 0.0], [0.0, 9.0]], None).unwrap();
    let m = rotate_extrude(&tri, &RotateExtrudeParams::default(), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    let n = t.segments(6.0);
    assert_eq!((s.verts, s.tris), (n as usize + 2, 2 * n as usize));
    close(s.volume, ngon_area(6.0, n) * 3.0, 1e-12);

    // touching the axis at a single point: two cones tip to tip is one profile
    let bow = polygon(&[[0.0, 0.0], [3.0, -4.0], [3.0, 4.0]], None).unwrap();
    let m = rotate_extrude(&bow, &RotateExtrudeParams::default(), &t, SRC).unwrap();
    valid(&m, SRC);

    // half disc gives a sphere
    let half_disc = sector(&SectorParams { r: 5.0, start: -90.0, angle: 180.0 }, &t).unwrap();
    let m = rotate_extrude(&half_disc, &RotateExtrudeParams::default(), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    under(s.volume, 4.0 / 3.0 * PI * 125.0, 4.0 * t.fe / 5.0);

    // shape with a hole
    let mut contours = square(&SquareParams::new([6.0, 6.0]), &t).unwrap().contours().to_vec();
    contours.push(circle(1.5, &t).unwrap().contours()[0].iter().map(|p| [p[0] + 3.0, p[1] + 3.0]).collect());
    let holed = Shape2D::new(contours).unwrap().translated([4.0, 0.0]).unwrap();
    let m = rotate_extrude(&holed, &RotateExtrudeParams::default(), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    // Pappus: V = 2 pi * centroid radius * area
    let n = t.segments(10.0);
    close(s.volume, 2.0 * PI * 7.0 * holed.area() * ngon_area(1.0, n) / PI, 1e-9);

    // errors
    let left = polygon(&[[-1.0, 0.0], [5.0, 0.0], [5.0, 5.0]], None).unwrap();
    let e = rotate_extrude(&left, &RotateExtrudeParams::default(), &t, SRC).unwrap_err();
    assert!(e.message.contains("X >= 0"), "{e}");
    assert!(rotate_extrude(&sec, &RotateExtrudeParams { angle: 0.0, start: 0.0 }, &t, SRC).is_err());
    assert!(rotate_extrude(&Shape2D::default(), &RotateExtrudeParams::default(), &t, SRC).is_err());
}

#[test]
fn rotate_extrude_partial() {
    let t = Tess::default();
    let sec = polygon(&[[8.0, 0.0], [10.0, 0.0], [10.0, 5.0], [8.0, 5.0]], None).unwrap();
    for &angle in &[1.0, 45.0, 90.0, 180.0, 270.0, 359.0, -90.0, -200.0] {
        let m = rotate_extrude(&sec, &RotateExtrudeParams { angle, start: 0.0 }, &t, SRC).unwrap();
        let s = valid(&m, SRC);
        let sweep = (angle as f64).abs();
        let steps = t.arc_segments(10.0, sweep);
        let per = 0.5 * (sweep.to_radians() / steps as f64).sin() * (100.0 - 64.0) * 5.0;
        close(s.volume, per * steps as f64, 1e-9);
        under(s.volume, sweep / 360.0 * PI * 36.0 * 5.0, 2.0 * t.fe / 10.0 + 1e-9);
    }
    // quarter turn: exact extents, and the sweep goes counter-clockwise from +X
    let m = rotate_extrude(&sec, &RotateExtrudeParams { angle: 90.0, start: 0.0 }, &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.min, s.max), ([0.0, 0.0, 0.0], [10.0, 10.0, 5.0]));
    let m = rotate_extrude(&sec, &RotateExtrudeParams { angle: -90.0, start: 0.0 }, &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.min, s.max), ([0.0, -10.0, 0.0], [10.0, 0.0, 5.0]));

    // partial sweep of a profile on the axis: wedge of a cone / cylinder
    let rect = polygon(&[[0.0, 0.0], [6.0, 0.0], [6.0, 4.0], [0.0, 4.0]], None).unwrap();
    let m = rotate_extrude(&rect, &RotateExtrudeParams { angle: 120.0, start: 30.0 }, &t, SRC).unwrap();
    let s = valid(&m, SRC);
    under(s.volume, PI * 36.0 * 4.0 / 3.0, 2.0 * t.fe / 6.0);
    let half_disc = sector(&SectorParams { r: 5.0, start: -90.0, angle: 180.0 }, &t).unwrap();
    let m = rotate_extrude(&half_disc, &RotateExtrudeParams { angle: 200.0, start: 0.0 }, &t, SRC).unwrap();
    let s = valid(&m, SRC);
    under(s.volume, 4.0 / 3.0 * PI * 125.0 * 200.0 / 360.0, 4.0 * t.fe / 5.0);
    // profile with a hole, partial: caps are triangulated with the hole
    let mut contours = square(&SquareParams::new([6.0, 6.0]), &t).unwrap().contours().to_vec();
    contours.push(circle(1.5, &t).unwrap().contours()[0].iter().map(|p| [p[0] + 3.0, p[1] + 3.0]).collect());
    let holed = Shape2D::new(contours).unwrap().translated([4.0, 0.0]).unwrap();
    let m = rotate_extrude(&holed, &RotateExtrudeParams { angle: 75.0, start: 0.0 }, &t, SRC).unwrap();
    valid(&m, SRC);
}

/// Triangles that lie flat (facing straight up or down) strictly between the two ends: the
/// steps of a rim that was built from offsets.
fn flat_steps(m: &Mesh, h: f64) -> usize {
    m.tris
        .iter()
        .filter(|t| {
            let [a, b, c] = t.map(|i| m.verts[i as usize]);
            let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            (n[2] / l).abs() > 0.999 && a[2] > 1e-9 && a[2] < h - 1e-9
        })
        .count()
}

#[test]
fn a_chamfer_larger_than_a_short_edge_still_gives_a_clean_rim() {
    // found by an agent: a corner rounded with r=12 left 1.1 mm of straight edge, and a chamfer
    // of 1.5 then made every rim of the part come out in 0.4 mm steps
    let t = Tess::default();
    let outline = polygon(&[[0.0, 0.0], [30.0, 0.0], [30.0, 20.0], [29.2, 20.8], [0.0, 20.8]], None).unwrap();
    assert!(outline.inset(1.5).is_err(), "the short edge is gone before 1.5");
    for (chamfer, fillet) in [([1.5, 0.0], [0.0; 2]), ([0.0, 1.5], [0.0; 2]), ([0.0; 2], [2.0, 0.0]), ([0.0; 2], [0.0, 2.0])] {
        let p = LinearExtrudeParams { chamfer, fillet, ..LinearExtrudeParams::new(6.0) };
        let m = linear_extrude(&outline, &p, &t, SRC).unwrap();
        valid(&m, SRC);
        assert_eq!(flat_steps(&m, 6.0), 0, "{chamfer:?} {fillet:?}");
        // every face of a chamfer leans 45 degrees, also next to the edge that went
        if fillet == [0.0; 2] {
            for tri in &m.tris {
                let [a, b, c] = tri.map(|i| m.verts[i as usize]);
                let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                let z = (n[2] / (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()).abs();
                assert!(z < 1e-9 || (z - 0.5f64.sqrt()).abs() < 1e-6 || z > 1.0 - 1e-9, "a face leans {z}");
            }
        }
    }
}

#[test]
fn a_chamfer_larger_than_the_radius_of_a_rounded_corner_still_gives_a_clean_rim() {
    let t = Tess::default();
    let plate = square(&SquareParams::new([40.0, 20.0]).r(3.0), &t).unwrap();
    assert!(plate.inset(4.0).is_err());
    let m = linear_extrude(&plate, &LinearExtrudeParams::new(10.0).chamfer(4.0, 0.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!(flat_steps(&m, 10.0), 0);
    // the bottom is the plate less 4 all round, with sharp corners from where the arcs are gone
    assert_eq!((s.min, s.max), ([0.0; 3], [40.0, 20.0, 10.0]));
    let low: Vec<[f64; 3]> = m.verts.iter().filter(|v| v[2] == 0.0).copied().collect();
    let (lo, hi) = low.iter().fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), v| ([lo[0].min(v[0]), lo[1].min(v[1])], [hi[0].max(v[0]), hi[1].max(v[1])]));
    assert!((lo[0] - 4.0).abs() < 1e-3 && (lo[1] - 4.0).abs() < 1e-3 && (hi[0] - 36.0).abs() < 1e-3 && (hi[1] - 16.0).abs() < 1e-3, "{lo:?} {hi:?}");
}
