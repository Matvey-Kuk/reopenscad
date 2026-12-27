mod common;
use common::*;
use reopenscad_shapes::shape2d::signed_area2;
use reopenscad_shapes::*;
use std::f64::consts::PI;

fn tri_ok(s: &Shape2D) {
    s.validate().unwrap_or_else(|e| panic!("shape invalid: {e}"));
    let t = triangulate(s).unwrap_or_else(|e| panic!("triangulate failed: {e}"));
    check_triangulation(s, &t).unwrap_or_else(|e| panic!("bad triangulation: {e}"));
}

#[test]
fn square_plain_and_treated() {
    let t = Tess::default();
    let s = square(&SquareParams::new([10.0, 4.0]), &t).unwrap();
    assert_eq!(s.area(), 40.0);
    assert_eq!(s.bounds().unwrap(), [[0.0, 0.0], [10.0, 4.0]]);
    tri_ok(&s);

    let s = square(&SquareParams::new([10.0, 4.0]).center(true), &t).unwrap();
    assert_eq!(s.bounds().unwrap(), [[-5.0, -2.0], [5.0, 2.0]]);

    // rounded: area = box - (4 - pi) r^2, minus at most perimeter-of-arcs * fe
    let r = 1.5;
    let s = square(&SquareParams::new([10.0, 4.0]).r(r), &t).unwrap();
    let want = 40.0 - (4.0 - PI) * r * r;
    assert!(s.area() <= want && s.area() >= want - 2.0 * PI * r * t.fe);
    assert_eq!(s.bounds().unwrap(), [[0.0, 0.0], [10.0, 4.0]]);
    tri_ok(&s);

    // fully round short side: a stadium
    let s = square(&SquareParams::new([10.0, 4.0]).r(2.0), &t).unwrap();
    let want = 40.0 - (4.0 - PI) * 4.0;
    assert!(s.area() <= want && s.area() >= want - 2.0 * PI * 2.0 * t.fe);
    assert_eq!(s.bounds().unwrap(), [[0.0, 0.0], [10.0, 4.0]]);
    tri_ok(&s);

    // fully round square: a circle
    let s = square(&SquareParams::new([6.0, 6.0]).r(3.0).center(true), &t).unwrap();
    under(s.area(), PI * 9.0, 2.0 * t.fe / 3.0);
    assert_eq!(s.bounds().unwrap(), [[-3.0, -3.0], [3.0, 3.0]]);
    tri_ok(&s);

    // chamfer
    let s = square(&SquareParams::new([10.0, 4.0]).chamfer(1.0), &t).unwrap();
    close(s.area(), 40.0 - 2.0, 1e-12);
    assert_eq!(s.contours()[0].len(), 8);
    tri_ok(&s);
    // chamfer at the limit: a diamond-ended shape with 6 points
    let s = square(&SquareParams::new([10.0, 4.0]).chamfer(2.0), &t).unwrap();
    close(s.area(), 40.0 - 8.0, 1e-12);
    assert_eq!(s.contours()[0].len(), 6);
    tri_ok(&s);

    // one value per corner, mixed
    let mut p = SquareParams::new([10.0, 8.0]);
    p.r = [0.0, 2.0, 0.0, 3.0];
    p.chamfer = [1.0, 0.0, 0.0, 0.0];
    let s = square(&p, &t).unwrap();
    let want = 80.0 - 0.5 - (1.0 - PI / 4.0) * (4.0 + 9.0);
    assert!(s.area() <= want && s.area() >= want - 0.02 * 10.0);
    tri_ok(&s);

    // errors
    assert!(square(&SquareParams::new([0.0, 4.0]), &t).is_err());
    assert!(square(&SquareParams::new([10.0, -4.0]), &t).is_err());
    assert!(square(&SquareParams::new([10.0, f64::NAN]), &t).is_err());
    let e = square(&SquareParams::new([10.0, 4.0]).r(2.5), &t).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Parameter);
    assert!(e.message.contains("too small"), "{e}");
    assert!(square(&SquareParams::new([10.0, 4.0]).r(-1.0), &t).is_err());
    let mut p = SquareParams::new([10.0, 4.0]).r(1.0);
    p.chamfer = [1.0; 4];
    assert!(square(&p, &t).unwrap_err().message.contains("only one"));
}

#[test]
fn circle_family() {
    let t = Tess::default();
    for &r in &[0.01, 0.3, 1.0, 12.5, 400.0, 5e4] {
        let c = circle(r, &t).unwrap();
        let n = c.contours()[0].len() as u32;
        assert_eq!(n, t.segments(r));
        close(c.area(), ngon_area(r, n), 1e-12);
        if n > 8 {
            under(c.area(), PI * r * r, 2.0 * t.fe / r);
        }
        // inscribed and exact extents
        assert_eq!(c.bounds().unwrap(), [[-r, -r], [r, r]]);
        for p in &c.contours()[0] {
            assert!(p[0].hypot(p[1]) <= r * (1.0 + 1e-15));
        }
        tri_ok(&c);
    }
    assert_eq!(circle(5.0, &Tess::with_fn(7)).unwrap().contours()[0].len(), 7);
    assert!(circle(0.0, &t).is_err());
    assert!(circle(f64::INFINITY, &t).is_err());

    let e = ellipse([10.0, 3.0], &t).unwrap();
    under(e.area(), PI * 30.0, 2.0 * t.fe / 3.0);
    assert_eq!(e.bounds().unwrap(), [[-10.0, -3.0], [10.0, 3.0]]);
    tri_ok(&e);
    assert!(ellipse([10.0, 0.0], &t).is_err());

    for &a in &[1.0, 30.0, 90.0, 135.0, 180.0, 270.0, 359.0, -45.0, -300.0] {
        let s = sector(&SectorParams { r: 10.0, start: 20.0, angle: a }, &t).unwrap();
        let want = PI * 100.0 * (a as f64).abs() / 360.0;
        under(s.area(), want, 2.0 * t.fe / 10.0 + 1e-9);
        tri_ok(&s);
    }
    let full = sector(&SectorParams { r: 10.0, start: 0.0, angle: 360.0 }, &t).unwrap();
    assert_eq!(full, circle(10.0, &t).unwrap());
    assert!(sector(&SectorParams { r: 10.0, start: 0.0, angle: 0.0 }, &t).is_err());
    // quarter sector has exact corners
    let q = sector(&SectorParams { r: 10.0, start: 0.0, angle: 90.0 }, &t).unwrap();
    assert_eq!(q.bounds().unwrap(), [[0.0, 0.0], [10.0, 10.0]]);
}

#[test]
fn ngon_and_slot() {
    let t = Tess::default();
    let h = ngon(6, NgonSize::Diameter(10.0)).unwrap();
    close(h.area(), ngon_area(5.0, 6), 1e-12);
    assert_eq!(h.contours()[0][0], [5.0, 0.0]);
    tri_ok(&h);
    // across flats: the Y extent of a hexagon with a corner on +X
    let h = ngon(6, NgonSize::Flats(10.0)).unwrap();
    let b = h.bounds().unwrap();
    close(b[1][1] - b[0][1], 10.0, 1e-14);
    close(h.area(), 6.0 * 25.0 * (PI / 6.0).tan(), 1e-12);
    let sq = ngon(4, NgonSize::Flats(10.0)).unwrap();
    close(sq.area(), 100.0, 1e-12);
    assert!(ngon(2, NgonSize::Diameter(10.0)).is_err());
    assert!(ngon(6, NgonSize::Flats(0.0)).is_err());
    for n in 3..40 {
        tri_ok(&ngon(n, NgonSize::Diameter(3.0)).unwrap());
    }

    let s = slot([0.0, 0.0], [20.0, 0.0], 6.0, &t).unwrap();
    let want = 20.0 * 6.0 + PI * 9.0;
    assert!(s.area() <= want && s.area() >= want - 2.0 * PI * 3.0 * t.fe);
    assert_eq!(s.bounds().unwrap(), [[-3.0, -3.0], [23.0, 3.0]]);
    tri_ok(&s);
    let s = slot([1.0, 2.0], [-7.0, 9.5], 2.0, &t).unwrap();
    let len = (8.0f64 * 8.0 + 7.5 * 7.5).sqrt();
    let want = len * 2.0 + PI;
    assert!(s.area() <= want && s.area() >= want - 2.0 * PI * t.fe);
    tri_ok(&s);
    // zero-length slot is a circle
    let s = slot([1.0, 2.0], [1.0, 2.0], 2.0, &t).unwrap();
    assert_eq!(s.contours()[0].len() as u32, t.segments(1.0));
    assert!(slot([0.0, 0.0], [1.0, 0.0], 0.0, &t).is_err());
}

#[test]
fn polygon_validation() {
    // closing point repeated, clockwise input: cleaned and turned CCW
    let s = polygon(&[[0.0, 0.0], [0.0, 5.0], [5.0, 5.0], [5.0, 0.0], [0.0, 0.0]], None).unwrap();
    assert_eq!(s.contours()[0].len(), 4);
    assert_eq!(s.area(), 25.0);
    // hole given counter-clockwise: turned clockwise
    let pts = [
        [0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0],
        [2.0, 2.0], [4.0, 2.0], [4.0, 4.0], [2.0, 4.0],
    ];
    let s = polygon(&pts, Some(&[vec![0, 1, 2, 3], vec![4, 5, 6, 7]])).unwrap();
    assert_eq!(s.area(), 96.0);
    assert!(signed_area2(&s.contours()[1]) < 0.0);
    tri_ok(&s);
    // island inside a hole
    let mut pts = pts.to_vec();
    pts.extend([[2.5, 2.5], [3.5, 2.5], [3.5, 3.5], [2.5, 3.5]]);
    let s = polygon(&pts, Some(&[vec![0, 1, 2, 3], vec![4, 5, 6, 7], vec![11, 10, 9, 8]])).unwrap();
    assert_eq!(s.area(), 97.0);
    tri_ok(&s);

    // bow tie
    let e = polygon(&[[0.0, 0.0], [4.0, 4.0], [4.0, 0.0], [0.0, 4.0]], None).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Geometry);
    assert!(e.message.contains("crosses"), "{e}");
    // hole crossing the outer boundary
    let e = polygon(
        &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [8.0, 2.0], [12.0, 2.0], [12.0, 4.0], [8.0, 4.0]],
        Some(&[vec![0, 1, 2, 3], vec![4, 5, 6, 7]]),
    )
    .unwrap_err();
    assert!(e.message.contains("cross"), "{e}");
    // too few points, zero area, bad index, spike, non-finite
    assert!(polygon(&[[0.0, 0.0], [1.0, 1.0]], None).is_err());
    assert!(polygon(&[[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]], None).is_err());
    assert!(polygon(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]], Some(&[vec![0, 1, 7]])).is_err());
    assert!(polygon(&[[0.0, 0.0], [4.0, 0.0], [2.0, 0.0], [2.0, 3.0]], None).is_err());
    assert!(polygon(&[[0.0, 0.0], [4.0, f64::NAN], [2.0, 1.0]], None).is_err());
}

#[test]
fn transforms_2d() {
    let t = Tess::default();
    let s = square(&SquareParams::new([4.0, 2.0]), &t).unwrap();
    let m = s.scaled([-1.0, 1.0]).unwrap();
    m.validate().unwrap();
    assert_eq!(m.area(), 8.0);
    assert_eq!(m.bounds().unwrap(), [[-4.0, 0.0], [0.0, 2.0]]);
    let r = s.rotated(90.0).unwrap();
    assert_eq!(r.bounds().unwrap(), [[-2.0, 0.0], [0.0, 4.0]]);
    assert!(s.scaled([0.0, 1.0]).is_err());
    let moved = s.translated([1.0, 1.0]).unwrap();
    assert_eq!(moved.bounds().unwrap(), [[1.0, 1.0], [5.0, 3.0]]);
}

#[test]
fn inset_rules() {
    let t = Tess::default();
    let s = square(&SquareParams::new([10.0, 6.0]), &t).unwrap();
    let i = s.inset(1.0).unwrap();
    close(i.area(), 8.0 * 4.0, 1e-12);
    let g = s.inset(-1.0).unwrap();
    close(g.area(), 12.0 * 8.0, 1e-12);
    // collapses at half the width
    let e = s.inset(3.0).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Limit);
    assert!(s.inset(3.5).is_err());
    // rounded corner: fine below the radius, an error at or above it
    let r = square(&SquareParams::new([20.0, 20.0]).r(3.0), &t).unwrap();
    r.inset(2.5).unwrap().validate().unwrap();
    assert_eq!(r.inset(3.0).unwrap_err().kind, ErrorKind::Limit);
    assert!(r.inset(4.0).is_err());
    // plate with a hole: the hole grows; fails when it reaches the edge
    let c = circle(3.0, &t).unwrap();
    let mut contours = square(&SquareParams::new([20.0, 20.0]).center(true), &t).unwrap().contours().to_vec();
    contours.push(c.contours()[0].clone());
    let plate = Shape2D::new(contours).unwrap();
    let i = plate.inset(2.0).unwrap();
    i.validate().unwrap();
    let want = 16.0 * 16.0 - PI * 25.0;
    assert!((i.area() - want).abs() < 0.5);
    assert!(plate.inset(3.6).is_err());
    // L shape: the inside corner mitres
    let l = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [4.0, 4.0], [4.0, 10.0], [0.0, 10.0]], None).unwrap();
    let i = l.inset(1.0).unwrap();
    close(i.area(), 8.0 * 2.0 + 2.0 * 6.0, 1e-12);
    assert!(l.inset(2.0).is_err());
}
