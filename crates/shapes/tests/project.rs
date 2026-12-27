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

#[test]
fn shadows() {
    let t = Tess::default();
    let c = cube(&CubeParams::new([10.0, 6.0, 3.0]), &t, 1).unwrap();
    let s = projection(&c, false).unwrap();
    assert_eq!((ok(&s), s.contours().len(), s.contours()[0].len()), (60.0, 1, 4));
    // tilted cube: a hexagon
    let tilted = rotate(&c, [30.0, 40.0, 0.0]).unwrap();
    let s = projection(&tilted, false).unwrap();
    ok(&s);
    assert_eq!((s.contours().len(), s.contours()[0].len()), (1, 6));
    // sphere: its equator polygon
    let sp = sphere(10.0, &Tess::with_fn(48), 1).unwrap();
    let s = projection(&sp, false).unwrap();
    close(ok(&s), ngon_area(10.0, 48), 1e-12);
    assert_eq!((s.contours().len(), s.contours()[0].len()), (1, 48));
    // a tube keeps its hole; lying on its side it is a rectangle
    let tube_m = tube(&TubeParams { r: 10.0, wall: 4.0, span: Span::Z { h: 8.0, center: false } }, &Tess::with_fn(32), 1).unwrap();
    let s = projection(&tube_m, false).unwrap();
    assert_eq!(s.contours().len(), 2);
    close(ok(&s), ngon_area(10.0, 32) - ngon_area(6.0, 32), 1e-12);
    let lying = rotate(&tube_m, [90.0, 0.0, 0.0]).unwrap();
    let s = projection(&lying, false).unwrap();
    assert_eq!(s.contours().len(), 1);
    assert!((ok(&s) - 20.0 * 8.0).abs() < 1e-9);
    // torus on edge: outer stadium with a lens-free middle
    let tor = torus(&TorusParams { major_r: 20.0, minor_r: 4.0 }, &Tess::with_fn(24), 1).unwrap();
    let s = projection(&rotate(&tor, [90.0, 0.0, 0.0]).unwrap(), false).unwrap();
    ok(&s);
    assert_eq!(s.contours().len(), 1);
    assert!(projection(&Mesh::default(), false).unwrap().is_empty());
    // text extruded and projected comes back as the same area
    let f = Fonts::bundled_only();
    let label = text(&TextParams::new("Boo8").font("Liberation Sans:style=Bold"), &f, &t).unwrap();
    let solid = linear_extrude(&label, &LinearExtrudeParams::new(2.0), &t, 1).unwrap();
    let back = projection(&solid, false).unwrap();
    close(ok(&back), label.area(), 1e-9);
    assert_eq!(back.contours().len(), label.contours().len());
}

#[test]
fn shadow_speed() {
    for (fe, what) in [(0.02, "sphere r=50"), (0.002, "sphere r=50, fine")] {
        let m = sphere(50.0, &Tess::with_fe(fe), 1).unwrap();
        let t0 = Instant::now();
        let s = projection(&m, false).unwrap();
        let took = t0.elapsed();
        ok(&s);
        assert_eq!(s.contours().len(), 1);
        assert!(s.area() < PI * 2500.0 && s.area() > PI * 2500.0 - 5.0);
        println!("projection of {what}: {} triangles -> {} points in {took:?}", m.tris.len(), s.point_count());
    }
    // a bumpy thing with lots of overlap: a long threaded rod seen from the side
    let rod = thread(&ThreadParams::new(16.0, 2.0, 60.0), &Tess::default(), 1).unwrap();
    let side = rotate(&rod, [90.0, 0.0, 0.0]).unwrap();
    let t0 = Instant::now();
    let s = projection(&side, false).unwrap();
    let took = t0.elapsed();
    ok(&s);
    println!("projection of a threaded rod from the side: {} triangles -> {} points in {took:?}", rod.tris.len(), s.point_count());
    assert!(s.area() > 60.0 * 13.0 && s.area() < 60.0 * 15.7);
}

#[test]
fn sections() {
    let t = Tess::default();
    let c = cube(&CubeParams::new([10.0, 6.0, 4.0]).center(true), &t, 1).unwrap();
    let s = projection(&c, true).unwrap();
    assert_eq!((ok(&s), s.contours()[0].len()), (60.0, 4));
    // standing on the plane: the footprint. Hanging under it: nothing. Clear of it: nothing.
    let up = translate(&c, [0.0, 0.0, 2.0]).unwrap();
    let s = projection(&up, true).unwrap();
    assert_eq!(ok(&s), 60.0);
    assert_eq!(s.bounds().unwrap(), [[-5.0, -3.0], [5.0, 3.0]]);
    assert!(projection(&translate(&c, [0.0, 0.0, -2.0]).unwrap(), true).unwrap().is_empty());
    assert!(projection(&translate(&c, [0.0, 0.0, 9.0]).unwrap(), true).unwrap().is_empty());
    // sphere through the middle: a ring of vertices lies exactly in the plane
    let sp = sphere(10.0, &Tess::with_fn(32), 1).unwrap();
    let s = projection(&sp, true).unwrap();
    close(ok(&s), ngon_area(10.0, 32), 1e-12);
    // off-centre: a smaller circle
    let s = projection(&translate(&sp, [0.0, 0.0, 6.0]).unwrap(), true).unwrap();
    assert!((ok(&s) - PI * 64.0).abs() < 8.0 && s.contours().len() == 1);
    // a tube gives a ring, a torus on edge two discs, a cone tip resting in the plane nothing
    let s = projection(&translate(&tube(&TubeParams { r: 10.0, wall: 4.0, span: Span::Z { h: 8.0, center: false } }, &Tess::with_fn(32), 1).unwrap(), [0.0, 0.0, -3.0]).unwrap(), true).unwrap();
    assert_eq!(s.contours().len(), 2);
    close(ok(&s), ngon_area(10.0, 32) - ngon_area(6.0, 32), 1e-9);
    let tor = rotate(&torus(&TorusParams { major_r: 20.0, minor_r: 4.0 }, &Tess::with_fn(24), 1).unwrap(), [90.0, 0.0, 0.0]).unwrap();
    let s = projection(&tor, true).unwrap();
    assert_eq!(s.contours().len(), 2);
    assert!((ok(&s) - 2.0 * PI * 16.0).abs() < 2.0);
    let cone = cylinder(&CylinderParams::cone(5.0, 4.0, 0.0), &t, 1).unwrap();
    assert!(projection(&cone, true).unwrap().area() > 0.0); // base on the plane
    let tip = rotate(&cone, [180.0, 0.0, 0.0]).unwrap(); // apex ... now hangs below
    assert!(projection(&tip, true).unwrap().is_empty());
    // random cuts through random solids: area equals the derivative of the volume below the plane
    let mut rng = Rng::new(77);
    let f = Fonts::bundled_only();
    let label = text(&TextParams::new("Rg%").font("Liberation Sans:style=Bold"), &f, &t).unwrap();
    let solid = linear_extrude(&label, &LinearExtrudeParams::new(6.0).twist(25.0).scale([0.8, 0.8]), &t, 1).unwrap();
    for _ in 0..40 {
        let m = rotate(&solid, [rng.range(-40.0, 40.0), rng.range(-40.0, 40.0), rng.range(0.0, 360.0)]).unwrap();
        let (lo, hi) = m.bounds().unwrap();
        let z = rng.range(lo[2], hi[2]);
        let s = projection(&translate(&m, [0.0, 0.0, -z]).unwrap(), true).unwrap();
        ok(&s);
    }
    // against the exact mesh boolean: a thin slab above the plane holds area * thickness
    for _ in 0..8 {
        let m = rotate(&solid, [rng.range(-40.0, 40.0), rng.range(-40.0, 40.0), rng.range(0.0, 360.0)]).unwrap();
        let (lo, hi) = m.bounds().unwrap();
        let z = rng.range(lo[2] + 0.2, hi[2] - 0.2);
        let m = translate(&m, [0.0, 0.0, -z]).unwrap();
        let s = projection(&m, true).unwrap();
        let eps = 1e-4;
        let slab = translate(&cube(&CubeParams::new([200.0, 200.0, eps]), &t, 1).unwrap(), [-100.0, -100.0, 0.0]).unwrap();
        let cut = reopenscad_geom::boolean(&m, &slab, reopenscad_geom::Op::Intersection).unwrap();
        let want = cut.volume() / eps;
        assert!((ok(&s) - want).abs() < 2e-3 * want.max(1.0), "{} {want}", s.area());
    }
    let rod = thread(&ThreadParams::new(16.0, 2.0, 20.0).fit(0.0), &Tess::with_fn(64), 1).unwrap();
    let t0 = Instant::now();
    let s = projection(&translate(&rod, [0.0, 0.0, -7.3]).unwrap(), true).unwrap();
    println!("section of a thread ({} triangles): {} points in {:?}", rod.tris.len(), s.point_count(), t0.elapsed());
    // every cross-section of a thread has the same area: pi * mean r^2 (inscribed: a little less)
    let want = ThreadParams::new(16.0, 2.0, 20.0).fit(0.0).volume() / 20.0;
    assert!(ok(&s) <= want && s.area() > want * 0.99, "{} {want}", s.area());
    // lengthwise: the classic sawtooth picture
    let s = projection(&rotate(&translate(&rod, [0.0, 0.0, -10.0]).unwrap(), [90.0, 0.0, 0.0]).unwrap(), true).unwrap();
    assert!(ok(&s) > 20.0 * 13.8 && s.area() < 20.0 * 16.0);
}
