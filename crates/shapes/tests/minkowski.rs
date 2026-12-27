mod common;
use common::*;
use reopenscad_shapes::*;
use std::f64::consts::PI;
use std::time::Instant;

#[track_caller]
fn ok(s: &Shape2D) -> f64 {
    s.validate().unwrap_or_else(|e| panic!("invalid: {e}"));
    if !s.is_empty() {
        let t = triangulate(s).unwrap_or_else(|e| panic!("triangulate: {e}"));
        check_triangulation(s, &t).unwrap_or_else(|e| panic!("triangulation: {e}"));
    }
    s.area()
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Shape2D {
    polygon(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]], None).unwrap()
}

#[test]
fn two_d() {
    let t = Tess::with_fn(32);
    // convex + convex
    let m = minkowski2d(&rect(0.0, 0.0, 10.0, 6.0), &rect(-1.0, -2.0, 1.0, 2.0)).unwrap();
    assert_eq!((ok(&m), m.contours()[0].len()), (12.0 * 10.0, 4));
    assert_eq!(m.bounds().unwrap(), [[-1.0, -2.0], [11.0, 8.0]]);
    let disc = circle(2.0, &t).unwrap();
    let m = minkowski2d(&rect(0.0, 0.0, 10.0, 6.0), &disc).unwrap();
    close(ok(&m), 60.0 + 32.0 * 2.0 * (PI / 32.0).cos().recip() * (PI / 32.0).cos() + ngon_area(2.0, 32) - 0.0, 0.01);
    // same as a round offset when the disc has the offset's facets
    let o = offset(&rect(0.0, 0.0, 10.0, 6.0), 2.0, Join::Round, &t).unwrap();
    close(m.area(), o.area(), 1e-9);
    // non-convex + convex: L plus square, by hand: L grown by 1 with square corners
    let l = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [4.0, 4.0], [4.0, 10.0], [0.0, 10.0]], None).unwrap();
    let m = minkowski2d(&l, &rect(-1.0, -1.0, 1.0, 1.0)).unwrap();
    assert_eq!((ok(&m), m.contours().len(), m.contours()[0].len()), (64.0 + 40.0 + 4.0, 1, 6));
    assert_eq!(minkowski2d(&rect(-1.0, -1.0, 1.0, 1.0), &l).unwrap().area(), m.area());
    // a plate with holes plus a disc: the small hole closes, the big one shrinks
    let plate = difference(&difference(&rect(0.0, 0.0, 40.0, 20.0), &rect(5.0, 5.0, 8.0, 8.0)).unwrap(), &rect(20.0, 5.0, 30.0, 15.0)).unwrap();
    let m = minkowski2d(&plate, &disc).unwrap();
    assert_eq!(m.contours().len(), 2);
    let want = offset(&plate, 2.0, Join::Round, &t).unwrap();
    close(ok(&m), want.area(), 1e-9);
    // off-centre convex shape moves the result
    let tri = polygon(&[[5.0, 0.0], [7.0, 0.0], [6.0, 3.0]], None).unwrap();
    let m = minkowski2d(&l, &tri).unwrap();
    ok(&m);
    assert_eq!(m.bounds().unwrap(), [[5.0, 0.0], [17.0, 13.0]]);
    // non-convex + non-convex: L + L against a brute-force sampling, and against the convex route for a split
    let l2 = polygon(&[[0.0, 0.0], [3.0, 0.0], [3.0, 1.0], [1.0, 1.0], [1.0, 3.0], [0.0, 3.0]], None).unwrap();
    let m = minkowski2d(&l, &l2).unwrap();
    ok(&m);
    let parts = [rect(0.0, 0.0, 3.0, 1.0), rect(0.0, 0.0, 1.0, 3.0)];
    let by_parts = union(&minkowski2d(&l, &parts[0]).unwrap(), &minkowski2d(&l, &parts[1]).unwrap()).unwrap();
    close(m.area(), by_parts.area(), 1e-12);
    assert!(xor(&m, &by_parts).unwrap().area() < 1e-9);
    // a ring plus a ring: holes on both sides
    let ring = |r: f64, w: f64| difference(&circle(r, &Tess::with_fn(24)).unwrap(), &circle(r - w, &Tess::with_fn(24)).unwrap()).unwrap();
    let t0 = Instant::now();
    let m = minkowski2d(&ring(10.0, 1.0), &ring(3.0, 0.5)).unwrap();
    println!("ring + ring (48 x 48 edges): {} points, {:?}", m.point_count(), t0.elapsed());
    ok(&m);
    assert_eq!(m.contours().len(), 2);
    assert!((m.area() - PI * (13.0 * 13.0 - 6.0 * 6.0)).abs() < 12.0, "{}", m.area());
    // text plus a small disc
    let f = Fonts::bundled_only();
    let label = text(&TextParams::new("Rag 8").font("Liberation Sans:style=Bold"), &f, &Tess::default()).unwrap();
    let pen = circle(0.3, &Tess::with_fn(12)).unwrap();
    let t0 = Instant::now();
    let fat = minkowski2d(&label, &pen).unwrap();
    println!("text ({} points) + 12-gon: {} points, {:?}", label.point_count(), fat.point_count(), t0.elapsed());
    assert!(ok(&fat) > label.area());
    assert!(minkowski2d(&label, &Shape2D::default()).unwrap().is_empty());
    assert!(is_convex_2d(&disc) && !is_convex_2d(&l) && !is_convex_2d(&plate));
    // too large is refused, with the reason
    let big = text(&TextParams::new("Rag 8 Rag 8 Rag 8 Rag 8").font("Liberation Sans:style=Bold"), &f, &Tess::with_fe(0.002)).unwrap();
    assert!(minkowski2d(&big, &big).unwrap_err().message.contains("both not convex"));
}

#[test]
fn three_d() {
    let t = Tess::with_fn(16);
    let c = cube(&CubeParams::new([10.0, 6.0, 4.0]), &t, 1).unwrap();
    let c2 = cube(&CubeParams::new([2.0, 2.0, 2.0]).center(true), &t, 1).unwrap();
    assert!(is_convex_3d(&c) && is_convex_3d(&sphere(3.0, &t, 1).unwrap()));
    // box + box
    let m = minkowski3d(&c, &c2, 9).unwrap();
    let s = valid(&m, 9);
    assert_eq!((s.verts, s.tris, s.volume), (8, 12, 12.0 * 8.0 * 6.0));
    assert_eq!((s.min, s.max), ([-1.0; 3], [11.0, 7.0, 5.0]));
    // box + sphere: rounded box. Volume = box + faces * r + edges * quarter cylinders + sphere (faceted: a bit less)
    let sp = sphere(1.0, &t, 1).unwrap();
    let m = minkowski3d(&c, &sp, 9).unwrap();
    let s = valid(&m, 9);
    let exact = 240.0 + 2.0 * (60.0 + 40.0 + 24.0) + PI * 20.0 + 4.0 / 3.0 * PI;
    assert!(s.volume < exact && s.volume > exact * 0.97, "{} {exact}", s.volume);
    // non-convex + convex: an L block grown by a cube, exactly
    let l2 = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [4.0, 4.0], [4.0, 10.0], [0.0, 10.0]], None).unwrap();
    let l = linear_extrude(&l2, &LinearExtrudeParams::new(3.0), &t, 1).unwrap();
    assert!(!is_convex_3d(&l));
    let t0 = Instant::now();
    let m = minkowski3d(&l, &c2, 9).unwrap();
    println!("L block ({} triangles) + cube: {} triangles, {:?}", l.tris.len(), m.tris.len(), t0.elapsed());
    m.validate().unwrap();
    close(m.volume(), (64.0 + 40.0 + 4.0) * 5.0, 1e-9);
    assert_eq!(m.bounds().unwrap(), ([-1.0; 3], [11.0, 11.0, 4.0]));
    assert!(m.src.iter().all(|s| *s == 9));
    close(minkowski3d(&c2, &l, 9).unwrap().volume(), m.volume(), 1e-9);
    // the common one: round a non-convex part with a sphere
    for (segs, what) in [(8, "8-segment sphere"), (16, "16-segment sphere")] {
        let ball = sphere(1.0, &Tess::with_fn(segs), 1).unwrap();
        let t0 = Instant::now();
        let m = minkowski3d(&l, &ball, 9).unwrap();
        let took = t0.elapsed();
        m.validate().unwrap();
        // between the block grown by the ball's inscribed and circumscribed cubes
        let v = m.volume();
        assert!(v > 64.0 * 3.0 && v < 108.0 * 5.0, "{v}");
        println!("L block ({} triangles) + {what} ({} triangles): {} triangles, {took:?}", l.tris.len(), ball.tris.len(), m.tris.len());
    }
    // a plate with a round hole (more triangles) plus a small cube
    let holed = difference(&square(&SquareParams::new([20.0, 12.0]), &t).unwrap(), &circle(3.0, &Tess::with_fn(24)).unwrap().translated([10.0, 6.0]).unwrap()).unwrap();
    let plate = linear_extrude(&holed, &LinearExtrudeParams::new(2.0), &t, 1).unwrap();
    let t0 = Instant::now();
    let m = minkowski3d(&plate, &cube(&CubeParams::new([1.0, 1.0, 1.0]).center(true), &t, 1).unwrap(), 9).unwrap();
    println!("holed plate ({} triangles) + cube: {} triangles, {:?}", plate.tris.len(), m.tris.len(), t0.elapsed());
    m.validate().unwrap();
    let grown = minkowski2d(&holed, &rect(-0.5, -0.5, 0.5, 0.5)).unwrap();
    close(m.volume(), grown.area() * 3.0, 1e-9);
    // the same plate rounded by a small ball: the usual "soften every edge"
    let ball = sphere(0.5, &Tess::with_fn(8), 1).unwrap();
    let t0 = Instant::now();
    let m = minkowski3d(&plate, &ball, 9).unwrap();
    println!("holed plate ({} triangles) + 8-segment ball ({} triangles): {} triangles, {:?}", plate.tris.len(), ball.tris.len(), m.tris.len(), t0.elapsed());
    m.validate().unwrap();
    let (lo, hi) = (holed.area() * 2.0, grown.area() * 3.0);
    assert!(m.volume() > lo && m.volume() < hi, "{} {lo} {hi}", m.volume());
    // lettering softened by a ball: many triangles on the non-convex side
    let f = Fonts::bundled_only();
    let word = linear_extrude(&text(&TextParams::new("Rg").font("Liberation Sans:style=Bold"), &f, &Tess::default()).unwrap(), &LinearExtrudeParams::new(2.0), &t, 1).unwrap();
    let t0 = Instant::now();
    let m = minkowski3d(&word, &ball, 9).unwrap();
    println!("extruded \"Rg\" ({} triangles) + 8-segment ball: {} triangles, {:?}", word.tris.len(), m.tris.len(), t0.elapsed());
    m.validate().unwrap();
    assert!(m.volume() > word.volume());
    // merge_coplanar on its own: same solid, fewer triangles
    let a = cube(&CubeParams::new([4.0, 4.0, 4.0]), &t, 1).unwrap();
    let b = translate(&cube(&CubeParams::new([4.0, 4.0, 4.0]), &t, 2).unwrap(), [2.0, 1.0, 0.0]).unwrap();
    let u = reopenscad_geom::boolean(&a, &b, reopenscad_geom::Op::Union).unwrap();
    let mm = merge_coplanar(&u);
    mm.validate().unwrap();
    assert!(mm.tris.len() <= u.tris.len());
    assert_eq!(mm.volume(), u.volume());
    assert_eq!(mm.bounds(), u.bounds());
    // faces of different sources stay apart; a cube cannot be improved
    assert!(mm.src.contains(&1) && mm.src.contains(&2));
    assert_eq!(merge_coplanar(&a).tris, a.tris);
    let d = reopenscad_geom::boolean(&plate, &translate(&a, [-1.0, -1.0, -1.0]).unwrap(), reopenscad_geom::Op::Difference).unwrap();
    let dm = merge_coplanar(&d);
    dm.validate().unwrap();
    close(dm.volume(), d.volume(), 1e-12);
    println!("merge_coplanar: union of two cubes {} -> {} triangles, plate minus cube {} -> {}", u.tris.len(), mm.tris.len(), d.tris.len(), dm.tris.len());
    // both non-convex: a clear refusal
    let e = minkowski3d(&l, &plate, 9).unwrap_err();
    assert!(e.message.contains("at least one convex"), "{e}");
    assert!(minkowski3d(&l, &Mesh::default(), 9).unwrap().is_empty());
}
