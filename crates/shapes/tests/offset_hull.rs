mod common;
use common::*;
use reopenscad_shapes::*;
use std::f64::consts::PI;

#[track_caller]
fn ok(s: &Shape2D) -> f64 {
    s.validate().unwrap_or_else(|e| panic!("invalid: {e}\n{s:?}"));
    if !s.is_empty() {
        let t = triangulate(s).unwrap_or_else(|e| panic!("triangulate: {e}\n{s:?}"));
        check_triangulation(s, &t).unwrap_or_else(|e| panic!("triangulation: {e}\n{s:?}"));
    }
    s.area()
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Shape2D {
    polygon(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]], None).unwrap()
}

#[test]
fn offset_square() {
    let t = Tess::default();
    let s = rect(0.0, 0.0, 10.0, 6.0);
    // mitre: exact
    let o = offset(&s, 1.0, Join::Miter, &t).unwrap();
    assert_eq!((ok(&o), o.contours()[0].len()), (96.0, 4));
    let o = offset(&s, -1.0, Join::Miter, &t).unwrap();
    assert_eq!((ok(&o), o.contours()[0].len()), (32.0, 4));
    // chamfered corners
    let o = offset(&s, 1.0, Join::Chamfer, &t).unwrap();
    assert!((ok(&o) - (96.0 - 2.0)).abs() < 1e-12);
    assert_eq!(o.contours()[0].len(), 8);
    // round: area = A + P d + pi d^2, inscribed arcs lose at most fe along them
    let o = offset(&s, 2.0, Join::Round, &t).unwrap();
    let want = 60.0 + 32.0 * 2.0 + PI * 4.0;
    assert!(ok(&o) <= want && o.area() >= want - 2.0 * PI * 2.0 * t.fe);
    assert_eq!(o.bounds().unwrap(), [[-2.0, -2.0], [12.0, 8.0]]);
    // inward round offset of a convex shape has sharp corners
    let o = offset(&s, -1.0, Join::Round, &t).unwrap();
    assert_eq!((ok(&o), o.contours()[0].len()), (32.0, 4));
    // collapse: exactly at and beyond half the width nothing is left
    assert!(offset(&s, -3.0, Join::Round, &t).unwrap().is_empty());
    assert!(offset(&s, -5.0, Join::Miter, &t).unwrap().is_empty());
    assert_eq!(offset(&s, 0.0, Join::Round, &t).unwrap(), s);
    assert!(offset(&s, f64::NAN, Join::Round, &t).is_err());
}

#[test]
fn offset_rounding_idiom() {
    // offset(r) offset(-r): rounds the outer corners, as the fixtures do
    let t = Tess::with_fn(24);
    let s = rect(0.0, 0.0, 2.1, 25.0);
    let o = offset(&offset(&s, -0.9, Join::Round, &t).unwrap(), 0.9, Join::Round, &t).unwrap();
    let a = ok(&o);
    let exact = 2.1 * 25.0 - (4.0 - PI) * 0.81;
    assert!(a <= exact + 1e-9 && a > exact - 0.05, "{a} vs {exact}");
    let b = o.bounds().unwrap();
    assert!((b[0][0]).abs() < 1e-12 && (b[1][0] - 2.1).abs() < 1e-12 && (b[1][1] - 25.0).abs() < 1e-12);
    // offset(-r) offset(r): rounds inside corners of an L
    let l = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [4.0, 4.0], [4.0, 10.0], [0.0, 10.0]], None).unwrap();
    let t = Tess::default();
    let o = offset(&offset(&l, 1.0, Join::Round, &t).unwrap(), -1.0, Join::Round, &t).unwrap();
    let a = ok(&o);
    let want = 64.0 + (1.0 - PI / 4.0);
    assert!((a - want).abs() < 0.02, "{a} vs {want}");
}

#[test]
fn offset_topology_changes() {
    let t = Tess::default();
    // dumbbell: two 10 x 10 squares joined by a neck 2 wide
    let d = union(&union(&rect(0.0, 0.0, 10.0, 10.0), &rect(20.0, 0.0, 30.0, 10.0)).unwrap(), &rect(9.0, 4.0, 21.0, 6.0)).unwrap();
    assert_eq!(d.contours().len(), 1);
    // inset by more than half the neck: splits in two
    let o = offset(&d, -1.5, Join::Miter, &t).unwrap();
    assert_eq!((ok(&o), o.contours().len()), (98.0, 2));
    // two squares 2 apart merge when grown by more than 1
    let two = union(&rect(0.0, 0.0, 10.0, 10.0), &rect(12.0, 0.0, 22.0, 10.0)).unwrap();
    let o = offset(&two, 1.5, Join::Miter, &t).unwrap();
    assert_eq!((ok(&o), o.contours().len()), (25.0 * 13.0, 1));
    // plate with holes: a small hole closes, a big one shrinks, when the plate grows
    let plate = difference(&difference(&rect(0.0, 0.0, 40.0, 20.0), &rect(5.0, 5.0, 7.0, 7.0)).unwrap(), &rect(20.0, 5.0, 30.0, 15.0)).unwrap();
    assert_eq!(plate.contours().len(), 3);
    let o = offset(&plate, 1.5, Join::Miter, &t).unwrap();
    assert_eq!((ok(&o), o.contours().len()), (43.0 * 23.0 - 49.0, 2));
    // inset: holes grow; the plate's islands vanish when thin
    let o = offset(&plate, -2.0, Join::Miter, &t).unwrap();
    assert_eq!(ok(&o), 36.0 * 16.0 - 36.0 - 14.0 * 14.0);
    // grow the holes until they merge with each other and break the rim
    let o = offset(&plate, -5.5, Join::Miter, &t).unwrap();
    ok(&o);
    assert!(offset(&plate, -11.0, Join::Round, &t).unwrap().is_empty());
    // an island inside a hole
    let ring = difference(&rect(0.0, 0.0, 30.0, 30.0), &rect(5.0, 5.0, 25.0, 25.0)).unwrap();
    let with_island = union(&ring, &rect(13.0, 13.0, 17.0, 17.0)).unwrap();
    assert_eq!(with_island.contours().len(), 3);
    let o = offset(&with_island, -2.1, Join::Miter, &t).unwrap();
    assert!((ok(&o) - (25.8 * 25.8 - 24.2 * 24.2)).abs() < 1e-9);
    assert_eq!(o.contours().len(), 2);
    // round: the hole grows with rounded corners
    let o = offset(&with_island, -2.1, Join::Round, &t).unwrap();
    let want = 25.8 * 25.8 - (400.0 + 80.0 * 2.1 + PI * 2.1 * 2.1);
    assert!(ok(&o) >= want && o.area() < want + 0.2, "{} vs {want}", o.area());
    let o = offset(&with_island, 4.5, Join::Miter, &t).unwrap();
    assert_eq!((ok(&o), o.contours().len()), (39.0 * 39.0, 1));
}

#[test]
fn offset_identities_random() {
    let mut rng = Rng::new(21);
    let t = Tess::with_fe(0.002);
    for round in 0..600 {
        // random star polygon, sometimes with a hole
        let n = 3 + rng.below(12) as usize;
        let mut angles: Vec<f64> = (0..n).map(|_| rng.f()).collect();
        angles.sort_by(|a, b| a.total_cmp(b));
        let pts: Vec<[f64; 2]> = angles.iter().map(|a| {
            let r = rng.range(3.0, 10.0);
            [r * (a * std::f64::consts::TAU).cos(), r * (a * std::f64::consts::TAU).sin()]
        }).collect();
        let Ok(mut s) = polygon(&pts, None) else { continue };
        if round % 3 == 0 {
            let h = circle(0.8, &t).unwrap();
            if let Ok(with) = difference(&s, &h) {
                s = with;
            }
        }
        let d = rng.range(0.05, 3.0);
        for join in [Join::Round, Join::Miter, Join::Chamfer] {
            let grown = offset(&s, d, join, &t).unwrap_or_else(|e| panic!("round {round}: {e}"));
            let shrunk = offset(&s, -d, join, &t).unwrap_or_else(|e| panic!("round {round}: {e}"));
            let (ag, a, ash) = (ok(&grown), s.area(), ok(&shrunk));
            assert!(ag > a && ash < a, "round {round} {join:?}: {ash} < {a} < {ag}");
            // the original lies inside the grown shape, the shrunk one inside the original
            assert!(difference(&s, &grown).unwrap().area() < 1e-9 * a, "round {round} {join:?}");
            assert!(difference(&shrunk, &s).unwrap().area() < 1e-9 * a, "round {round} {join:?}");
        }
        // round offset: every vertex of the result is at distance d from the outline (within fe)
        let grown = offset(&s, d, Join::Round, &t).unwrap();
        for p in grown.contours().iter().flatten() {
            let mut best = f64::INFINITY;
            for c in s.contours() {
                for k in 0..c.len() {
                    let (a, b) = (c[k], c[(k + 1) % c.len()]);
                    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                    let u = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                    best = best.min((a[0] + u * dx - p[0]).hypot(a[1] + u * dy - p[1]));
                }
            }
            // arc vertices are at d; crossings of arc chords up to fe closer
            assert!(best <= d + 1e-9 && best >= d - t.fe - 1e-9, "round {round}: vertex at distance {best}, want {d}");
        }
    }
}

#[test]
fn band_ring() {
    let t = Tess::default();
    let s = rect(0.0, 0.0, 20.0, 10.0);
    let b = band(&s, -1.0, -2.0, &t).unwrap();
    assert_eq!((ok(&b), b.contours().len()), (18.0 * 8.0 - 16.0 * 6.0, 2));
    let b2 = band(&s, -2.0, -1.0, &t).unwrap();
    assert_eq!(b2.area(), b.area());
    let b = band(&s, 0.0, 1.5, &t).unwrap();
    let want = 60.0 * 1.5 + PI * 2.25;
    assert!(ok(&b) <= want && b.area() > want - 0.2);
    let c = circle(10.0, &t).unwrap();
    let b = band(&c, -0.5, 0.5, &t).unwrap();
    assert!((ok(&b) - 2.0 * PI * 10.0).abs() < 0.2);
    assert!(band(&s, 1.0, 1.0, &t).is_err());
}

#[test]
fn hull_2d() {
    let t = Tess::default();
    let a = rect(0.0, 0.0, 2.0, 2.0);
    let b = rect(8.0, 0.0, 10.0, 2.0);
    let h = hull2d(&[&a, &b]).unwrap();
    assert_eq!((ok(&h), h.contours()[0].len()), (20.0, 4)); // collinear points dropped
    // grid of points: only the four corners remain
    let pts: Vec<[f64; 2]> = (0..100).map(|i| [(i % 10) as f64, (i / 10) as f64]).collect();
    assert_eq!(hull_points(&pts).len(), 4);
    assert!(hull_points(&[[0.0, 0.0], [1.0, 1.0], [2.0, 2.0], [5.0, 5.0]]).is_empty());
    assert!(hull2d(&[&Shape2D::default()]).unwrap().is_empty());
    // the fixtures' post: hull of two circles is a stadium
    let c1 = circle(6.0, &Tess::with_fn(48)).unwrap();
    let c2 = c1.translated([0.0, 30.0]).unwrap();
    let h = hull2d(&[&c1, &c2]).unwrap();
    let want = 12.0 * 30.0 + ngon_area(6.0, 48);
    assert!((ok(&h) - want).abs() < 1e-9);
    assert_eq!(h.contours()[0].len(), 50);
    // random: hull contains all points, is convex
    let mut rng = Rng::new(3);
    for _ in 0..300 {
        let n = 3 + rng.below(200) as usize;
        let snap = rng.below(2) == 0;
        let pts: Vec<[f64; 2]> = (0..n).map(|_| {
            let (x, y) = (rng.range(-5.0, 5.0), rng.range(-5.0, 5.0));
            if snap { [x.round(), y.round()] } else { [x, y] }
        }).collect();
        let h = hull_points(&pts);
        if h.is_empty() { continue; }
        let m = h.len();
        for k in 0..m {
            assert!(orient2d(h[k], h[(k + 1) % m], h[(k + 2) % m]) > 0.0);
            for p in &pts {
                assert!(orient2d(h[k], h[(k + 1) % m], *p) >= 0.0);
            }
        }
    }
    let _ = t;
}

#[test]
fn hull_3d() {
    let t = Tess::default();
    // a cube's points plus points inside, on faces, on edges: 8 vertices, 12 triangles
    let mut pts = Vec::new();
    for i in 0..5 {
        for j in 0..5 {
            for k in 0..5 {
                pts.push([i as f64, j as f64, k as f64]);
            }
        }
    }
    let m = hull3d_points(&pts, 3).unwrap();
    let s = valid(&m, 3);
    assert_eq!((s.verts, s.tris, s.volume), (8, 12, 64.0));
    // two cubes: a box
    let a = cube(&CubeParams::new([1.0, 1.0, 1.0]), &t, 1).unwrap();
    let b = translate(&a, [4.0, 0.0, 0.0]).unwrap();
    let m = hull3d(&[&a, &b], 3).unwrap();
    let s = valid(&m, 3);
    assert_eq!((s.verts, s.tris, s.volume), (8, 12, 5.0));
    // cube and a point above: flat sides stay whole
    let mut p2 = a.verts.clone();
    p2.push([0.5, 0.5, 3.0]);
    let m = hull3d_points(&p2, 3).unwrap();
    let s = valid(&m, 3);
    assert_eq!((s.verts, s.tris), (9, 14));
    assert!((s.volume - (1.0 + 2.0 / 3.0)).abs() < 1e-12);
    // sphere: hull is the sphere itself
    let sp = sphere(5.0, &Tess::with_fn(24), 1).unwrap();
    let m = hull3d(&[&sp], 3).unwrap();
    let s = valid(&m, 3);
    assert!((s.volume - sp.volume()).abs() < 1e-9 * s.volume);
    assert_eq!(s.verts, sp.verts.len());
    // two spheres: a capsule-like body
    let sp2 = translate(&sp, [0.0, 0.0, 20.0]).unwrap();
    let m = hull3d(&[&sp, &sp2], 3).unwrap();
    let s = valid(&m, 3);
    assert!(s.volume > 2.0 * sp.volume() && s.volume < 4.0 / 3.0 * PI * 125.0 + PI * 25.0 * 20.0);
    // cylinders: big flat caps are single fans
    let c = cylinder(&CylinderParams::new(2.0, 6.0), &Tess::with_fn(48), 1).unwrap();
    let c2 = translate(&c, [0.0, 30.0, 0.0]).unwrap();
    let m = hull3d(&[&c, &c2], 3).unwrap();
    let s = valid(&m, 3);
    assert!((s.volume - 2.0 * (12.0 * 30.0 + ngon_area(6.0, 48))).abs() < 1e-9);
    assert_eq!((s.verts, s.tris), (100, 2 * 48 + 2 * 50)); // 50-gon caps (48 tris each) + 50 side quads

    // degenerate inputs
    assert!(hull3d_points(&[[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]], 3).is_err());
    assert!(hull3d_points(&[[0.0; 3], [1.0, 1.0, 1.0], [2.0, 2.0, 2.0], [3.0, 3.0, 3.0]], 3).is_err());
    assert!(hull3d_points(&[[0.0; 3]], 3).is_err());

    // random, including integer grids (lots of coplanar and collinear points)
    let mut rng = Rng::new(8);
    for round in 0..400 {
        let n = 4 + rng.below(300) as usize;
        let snap = round % 2 == 0;
        let ball = round % 3 == 0;
        let pts: Vec<[f64; 3]> = (0..n).map(|_| {
            let mut p = [rng.range(-4.0, 4.0), rng.range(-4.0, 4.0), rng.range(-4.0, 4.0)];
            if ball {
                let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-9);
                p = [p[0] / l * 4.0, p[1] / l * 4.0, p[2] / l * 4.0];
            }
            if snap { [p[0].round(), p[1].round(), p[2].round()] } else { p }
        }).collect();
        let m = match hull3d_points(&pts, 3) {
            Ok(m) => m,
            Err(e) => {
                assert!(e.message.contains("one plane") || e.message.contains("one line"), "round {round}: {e}");
                continue;
            }
        };
        let s = check_mesh(&m, 3).unwrap_or_else(|e| panic!("round {round}: {e}"));
        assert!(s.volume > 0.0);
        // every input point is inside or on every face plane, and no two neighbouring triangles of
        // different flat sides are coplanar... checked via: all points on or below each triangle
        for tri in &m.tris {
            let (a, b, c) = (m.verts[tri[0] as usize], m.verts[tri[1] as usize], m.verts[tri[2] as usize]);
            for p in &pts {
                assert!(reopenscad_geom::predicates::orient3d(&a, &b, &c, p) <= 0, "round {round}: point outside hull");
            }
        }
    }
}
