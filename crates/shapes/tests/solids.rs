mod common;
use common::*;
use reopenscad_shapes::*;
use std::f64::consts::PI;
use std::time::Instant;

const SRC: u32 = 77;

fn rounded_box_volume(s: [f64; 3], r: f64) -> f64 {
    let (a, b, c) = (s[0] - 2.0 * r, s[1] - 2.0 * r, s[2] - 2.0 * r);
    a * b * c + 2.0 * r * (a * b + b * c + a * c) + PI * r * r * (a + b + c) + 4.0 / 3.0 * PI * r * r * r
}

fn chamfered_box_volume(s: [f64; 3], c: f64) -> f64 {
    let (w, l, iz) = (s[0] - 2.0 * c, s[1] - 2.0 * c, s[2] / 2.0 - c);
    2.0 * iz * (s[0] * s[1] - 2.0 * c * c) + 2.0 * (w * l * c + (w + l) * c * c + 2.0 / 3.0 * c * c * c)
}

#[test]
fn cube_plain() {
    let t = Tess::default();
    let m = cube(&CubeParams::new([2.0, 3.0, 4.0]), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.verts, s.tris), (8, 12));
    assert_eq!(s.volume, 24.0);
    assert_eq!(s.area, 52.0);
    assert_eq!((s.min, s.max), ([0.0; 3], [2.0, 3.0, 4.0]));
    let m = cube(&CubeParams::new([2.0, 3.0, 4.0]).center(true), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.min, s.max), ([-1.0, -1.5, -2.0], [1.0, 1.5, 2.0]));

    for bad in [[0.0, 1.0, 1.0], [1.0, -1.0, 1.0], [1.0, 1.0, f64::NAN], [1.0, f64::INFINITY, 1.0]] {
        let e = cube(&CubeParams::new(bad), &t, SRC).unwrap_err();
        assert_eq!(e.kind, ErrorKind::Parameter);
        assert!(e.message.contains("cube size"), "{e}");
    }
    assert!(cube(&CubeParams::new([1.0; 3]).round(0.6), &t, SRC).unwrap_err().message.contains("half"));
    assert!(cube(&CubeParams::new([1.0; 3]).chamfer(0.6), &t, SRC).is_err());
    assert!(cube(&CubeParams::new([1.0; 3]).round(-0.1), &t, SRC).is_err());
    assert!(cube(&CubeParams::new([1.0; 3]).round(0.1).chamfer(0.1), &t, SRC).is_err());
}

#[test]
fn cube_rounded_and_chamfered() {
    let t = Tess::default();
    let size = [20.0, 12.0, 8.0];
    let m = cube(&CubeParams::new(size).round(2.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.min, s.max), ([0.0; 3], size));
    let want = rounded_box_volume(size, 2.0);
    // surface stays within fe of nominal: volume deficit below area * fe
    assert!(s.volume <= want && s.volume >= want - s.area * t.fe, "{} vs {want}", s.volume);
    // and noticeably better than that in practice
    assert!(want - s.volume < 0.25 * s.area * t.fe);

    // fully round in one, two and three directions
    for size in [[20.0, 12.0, 8.0], [20.0, 8.0, 8.0], [8.0, 8.0, 8.0], [8.0, 20.0, 8.0], [8.0, 8.0, 30.0]] {
        let m = cube(&CubeParams::new(size).round(4.0).center(true), &t, SRC).unwrap();
        let s = valid(&m, SRC);
        let want = rounded_box_volume(size, 4.0);
        assert!(s.volume <= want * (1.0 + 1e-12) && s.volume >= want - s.area * t.fe);
        for k in 0..3 {
            assert_eq!((s.min[k], s.max[k]), (-size[k] / 2.0, size[k] / 2.0));
        }
    }
    // a fully round cube is a sphere
    let m = cube(&CubeParams::new([8.0; 3]).round(4.0), &t, SRC).unwrap();
    under(valid(&m, SRC).volume, 4.0 / 3.0 * PI * 64.0, 3.0 * t.fe / 4.0);

    let m = cube(&CubeParams::new(size).chamfer(1.5), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    close(s.volume, chamfered_box_volume(size, 1.5), 1e-12);
    assert_eq!((s.verts, s.tris), (24, 44));
    assert_eq!((s.min, s.max), ([0.0; 3], size));
    // chamfer at the limit, down to an octahedron
    for size in [[20.0, 12.0, 8.0], [20.0, 8.0, 8.0], [8.0, 8.0, 8.0]] {
        let m = cube(&CubeParams::new(size).chamfer(4.0), &t, SRC).unwrap();
        close(valid(&m, SRC).volume, chamfered_box_volume(size, 4.0), 1e-12);
    }
    let m = cube(&CubeParams::new([8.0; 3]).chamfer(4.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.verts, s.tris), (6, 8));
    close(s.volume, 4.0 / 3.0 * 64.0, 1e-12);
}

#[test]
fn sphere_basics() {
    let t = Tess::default();
    for &r in &[0.5, 1.0, 5.0, 37.0, 250.0] {
        let m = sphere(r, &t, SRC).unwrap();
        let s = valid(&m, SRC);
        let want = 4.0 / 3.0 * PI * r * r * r;
        // inscribed, surface within fe: relative volume deficit below 3 fe / r
        under(s.volume, want, 3.0 * t.fe / r);
        for k in 0..3 {
            assert_eq!((s.min[k], s.max[k]), (-r, r));
        }
        // every vertex on the sphere, every facet centre within fe of it
        for v in &m.verts {
            let d = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            assert!((d - r).abs() < r * 1e-14);
        }
        for tri in &m.tris {
            let c: Vec<f64> = (0..3).map(|k| (0..3).map(|i| m.verts[tri[i] as usize][k]).sum::<f64>() / 3.0).collect();
            let d = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
            assert!(r - d <= t.fe * (1.0 + 1e-9), "facet centre {} below the surface (r={r})", r - d);
        }
    }
    // poles are single vertices with fans: V = n (m - 1) + 2, T = 2 n (m - 1)
    let m = sphere(10.0, &Tess::with_fn(16), SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.verts, s.tris), (16 * 7 + 2, 2 * 16 * 7));
    let m = sphere(10.0, &Tess::with_fn(3), SRC).unwrap();
    valid(&m, SRC);
    let m = sphere(10.0, &Tess::with_fn(5), SRC).unwrap();
    valid(&m, SRC);
    assert!(sphere(0.0, &t, SRC).is_err());
    assert!(sphere(-1.0, &t, SRC).is_err());
    assert!(sphere(f64::NAN, &t, SRC).is_err());
}

#[test]
fn sphere_is_fast() {
    // pick fe so the sphere has about 100k triangles
    let t = Tess::with_fn(318);
    let m = sphere(50.0, &t, SRC).unwrap();
    assert!(m.tris.len() > 95_000 && m.tris.len() < 105_000, "{}", m.tris.len());
    let start = Instant::now();
    let rounds = 20;
    for _ in 0..rounds {
        let m = sphere(50.0, &t, SRC).unwrap();
        std::hint::black_box(&m);
    }
    let per = start.elapsed() / rounds;
    println!("sphere with {} triangles: {per:?}", m.tris.len());
    assert!(per.as_millis() < 20, "sphere took {per:?}");
    valid(&m, SRC);
}

#[test]
fn torus_basics() {
    let t = Tess::default();
    for &(big, small) in &[(10.0, 2.0), (30.0, 0.5), (5.0, 4.9), (8.0, 8.0)] {
        let m = torus(&TorusParams { major_r: big, minor_r: small }, &t, SRC).unwrap();
        let s = valid(&m, SRC);
        under(s.volume, 2.0 * PI * PI * big * small * small, 3.0 * t.fe / small);
        assert_eq!((s.min[0], s.max[0]), (-(big + small), big + small));
        assert_eq!((s.min[2], s.max[2]), (-small, small));
    }
    assert!(torus(&TorusParams { major_r: 2.0, minor_r: 3.0 }, &t, SRC).unwrap_err().message.contains("cross"));
    assert!(torus(&TorusParams { major_r: 0.0, minor_r: 3.0 }, &t, SRC).is_err());
    assert!(torus(&TorusParams { major_r: 3.0, minor_r: 0.0 }, &t, SRC).is_err());
}

#[test]
fn cylinder_and_cone() {
    let t = Tess::default();
    let m = cylinder(&CylinderParams::new(10.0, 5.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    let n = t.segments(5.0);
    close(s.volume, ngon_area(5.0, n) * 10.0, 1e-12);
    under(s.volume, PI * 250.0, 2.0 * t.fe / 5.0);
    assert_eq!((s.min, s.max), ([-5.0, -5.0, 0.0], [5.0, 5.0, 10.0]));
    // caps are fans around one centre vertex: V = 2n + 2, T = 4n
    assert_eq!((s.verts, s.tris), (2 * n as usize + 2, 4 * n as usize));

    let m = cylinder(&CylinderParams::new(10.0, 5.0).center(true), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.min[2], s.max[2]), (-5.0, 5.0));

    // cone with a tip: one apex vertex
    let m = cylinder(&CylinderParams::cone(9.0, 4.0, 0.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    let n = t.segments(4.0);
    assert_eq!((s.verts, s.tris), (n as usize + 2, 2 * n as usize));
    close(s.volume, ngon_area(4.0, n) * 3.0, 1e-12);
    // inverted cone and frustum
    let m = cylinder(&CylinderParams::cone(9.0, 0.0, 4.0), &t, SRC).unwrap();
    close(valid(&m, SRC).volume, ngon_area(4.0, n) * 3.0, 1e-12);
    let m = cylinder(&CylinderParams::cone(9.0, 4.0, 2.0), &t, SRC).unwrap();
    let (a1, a2) = (ngon_area(4.0, n), ngon_area(2.0, n));
    close(valid(&m, SRC).volume, 3.0 * (a1 + a2 + (a1 * a2).sqrt()), 1e-12);

    // errors
    let e = cylinder(&CylinderParams::new(0.0, 5.0), &t, SRC).unwrap_err();
    assert!(e.message.contains("h must be greater than 0"), "{e}");
    assert!(cylinder(&CylinderParams::new(-1.0, 5.0), &t, SRC).is_err());
    assert!(cylinder(&CylinderParams::new(1.0, 0.0), &t, SRC).is_err());
    assert!(cylinder(&CylinderParams::new(1.0, -2.0), &t, SRC).is_err());
    assert!(cylinder(&CylinderParams::new(f64::NAN, 2.0), &t, SRC).is_err());
    let e = cylinder(&CylinderParams::between([1.0, 2.0, 3.0], [1.0, 2.0, 3.0], 2.0), &t, SRC).unwrap_err();
    assert!(e.message.contains("same point"), "{e}");
}

#[test]
fn cylinder_rims() {
    let t = Tess::default();
    let (h, r, c) = (10.0, 5.0, 1.0);
    // chamfer: exact volume of the faceted solid
    let m = cylinder(&CylinderParams::new(h, r).chamfer(c), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    let n = t.segments(r);
    let (a1, a2) = (ngon_area(r, n), ngon_area(r - c, n));
    let frustum = c / 3.0 * (a1 + a2 + (a1 * a2).sqrt());
    close(s.volume, a1 * (h - 2.0 * c) + 2.0 * frustum, 1e-12);
    assert_eq!((s.min, s.max), ([-r, -r, 0.0], [r, r, h]));

    // rounding: volume of a cylinder with quarter-torus rims
    let rr = 2.0;
    let m = cylinder(&CylinderParams::new(h, r).round(rr), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    let rim = |big: f64, small: f64| {
        // solid of revolution of a quarter disc at distance `big` plus the inner disc
        PI * big * big * small + PI * PI / 2.0 * big * small * small + 2.0 / 3.0 * PI * small * small * small
    };
    let want = PI * r * r * (h - 2.0 * rr) + 2.0 * rim(r - rr, rr);
    assert!(s.volume <= want && s.volume >= want - s.area * t.fe, "{} vs {want}", s.volume);
    assert_eq!((s.min, s.max), ([-r, -r, 0.0], [r, r, h]));

    // fully rounded: r = radius and 2 r = h gives a sphere
    let m = cylinder(&CylinderParams::new(10.0, 5.0).round(5.0).center(true), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    under(s.volume, 4.0 / 3.0 * PI * 125.0, 3.0 * t.fe / 5.0);
    // r = radius only: capsule-like
    let m = cylinder(&CylinderParams::new(30.0, 5.0).round(5.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    under(s.volume, PI * 25.0 * 20.0 + 4.0 / 3.0 * PI * 125.0, 3.0 * t.fe / 5.0);
    // chamfer at the limits: double cone
    let m = cylinder(&CylinderParams::new(10.0, 5.0).chamfer(5.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    close(s.volume, 2.0 * ngon_area(5.0, t.segments(5.0)) * 5.0 / 3.0, 1e-12);

    // separate bottom and top, on a cone
    let mut p = CylinderParams::cone(12.0, 8.0, 4.0);
    p.round = [1.5, 0.0];
    p.chamfer = [0.0, 0.8];
    let m = cylinder(&p, &t, SRC).unwrap();
    let s = valid(&m, SRC);
    let plain = PI * 12.0 / 3.0 * (64.0 + 16.0 + 32.0);
    assert!(s.volume < plain && s.volume > plain * 0.95);
    // rim treatment on a cone tip is ignored
    let m = cylinder(&CylinderParams::cone(12.0, 8.0, 0.0).round(1.0), &t, SRC).unwrap();
    valid(&m, SRC);

    // does not fit
    for p in [
        CylinderParams::new(10.0, 5.0).round(5.1),
        CylinderParams::new(10.0, 5.0).chamfer(5.1),
        CylinderParams::new(3.0, 5.0).round(1.6),
        CylinderParams::new(3.0, 5.0).chamfer(1.6),
    ] {
        let e = cylinder(&p, &t, SRC).unwrap_err();
        assert!(e.message.contains("does not fit"), "{e}");
    }
    assert!(cylinder(&CylinderParams::new(10.0, 5.0).round(1.0).chamfer(1.0), &t, SRC).is_err());
    assert!(cylinder(&CylinderParams::new(10.0, 5.0).round(-1.0), &t, SRC).is_err());
}

#[test]
fn cylinder_between_points() {
    let t = Tess::default();
    let straight = valid(&cylinder(&CylinderParams::new(13.0, 2.0), &t, SRC).unwrap(), SRC);
    for (from, to) in [
        ([0.0, 0.0, 0.0], [0.0, 0.0, 13.0]),
        ([1.0, 2.0, 3.0], [1.0, 2.0, -10.0]),
        ([0.0, 0.0, 0.0], [13.0, 0.0, 0.0]),
        ([0.0, 0.0, 0.0], [3.0, 4.0, 12.0]),
        ([5.0, 5.0, 5.0], [5.0 + 1e-7, 5.0, -8.0]),
        ([5.0, 5.0, 5.0], [2.0, 1.0, -7.0]),
    ] {
        let m = cylinder(&CylinderParams::between(from, to, 2.0).round(0.5), &t, SRC).unwrap();
        let s = valid(&m, SRC);
        let plain = valid(&cylinder(&CylinderParams::between(from, to, 2.0), &t, SRC).unwrap(), SRC);
        close(plain.volume, straight.volume, 1e-9);
        assert!(s.volume < plain.volume);
        // both end points are inside the bounding box, caps reach them
        for k in 0..3 {
            assert!(plain.min[k] <= from[k].min(to[k]) + 1e-9 && plain.max[k] >= from[k].max(to[k]) - 1e-9);
        }
    }
    // exact placement for an axis-aligned case
    let m = cylinder(&CylinderParams::between([1.0, 2.0, 3.0], [1.0, 2.0, 8.0], 2.0), &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.min, s.max), ([-1.0, 0.0, 3.0], [3.0, 4.0, 8.0]));
}

#[test]
fn tube_capsule_wedge() {
    let t = Tess::default();
    let m = tube(&TubeParams { r: 10.0, wall: 2.0, span: Span::Z { h: 5.0, center: false } }, &t, SRC).unwrap();
    let s = valid(&m, SRC);
    let n = t.segments(10.0);
    close(s.volume, (ngon_area(10.0, n) - ngon_area(8.0, n)) * 5.0, 1e-12);
    assert_eq!((s.verts, s.tris), (4 * n as usize, 8 * n as usize));
    let e = tube(&TubeParams { r: 10.0, wall: 10.0, span: Span::Z { h: 5.0, center: false } }, &t, SRC).unwrap_err();
    assert!(e.message.contains("wall"), "{e}");
    assert!(tube(&TubeParams { r: 10.0, wall: 0.0, span: Span::Z { h: 5.0, center: false } }, &t, SRC).is_err());
    assert!(tube(&TubeParams { r: 10.0, wall: 1.0, span: Span::Z { h: 0.0, center: false } }, &t, SRC).is_err());
    let m = tube(&TubeParams { r: 3.0, wall: 1.0, span: Span::Between { from: [0.0; 3], to: [4.0, 4.0, 2.0] } }, &t, SRC)
        .unwrap();
    let n = t.segments(3.0);
    close(valid(&m, SRC).volume, (ngon_area(3.0, n) - ngon_area(2.0, n)) * 6.0, 1e-9);

    for (from, to) in [([0.0; 3], [0.0, 0.0, 20.0]), ([1.0, 1.0, 1.0], [9.0, -3.0, 4.0]), ([2.0; 3], [2.0; 3])] {
        let m = capsule(from, to, 3.0, &t, SRC).unwrap();
        let s = valid(&m, SRC);
        let len = (0..3).map(|k| (to[k] - from[k]) * (to[k] - from[k])).sum::<f64>().sqrt();
        under(s.volume, PI * 9.0 * len + 4.0 / 3.0 * PI * 27.0, 3.0 * t.fe / 3.0);
    }
    let m = capsule([0.0; 3], [0.0, 0.0, 20.0], 3.0, &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.min, s.max), ([-3.0, -3.0, -3.0], [3.0, 3.0, 23.0]));
    assert!(capsule([0.0; 3], [1.0; 3], 0.0, &t, SRC).is_err());

    let m = wedge(&WedgeParams { size: [4.0, 5.0, 6.0], center: false }, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!(s.volume, 60.0);
    assert_eq!((s.min, s.max), ([0.0; 3], [4.0, 5.0, 6.0]));
    // full height at x = 0, nothing at x = size.x
    assert!(m.verts.iter().all(|v| v[0] == 0.0 || v[2] == 0.0));
    assert!(wedge(&WedgeParams { size: [4.0, 0.0, 6.0], center: false }, SRC).is_err());
}

#[test]
fn polyhedron_rules() {
    let pts = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 4.0, 0.0], [0.0, 4.0, 0.0], [2.0, 2.0, 3.0]];
    // OpenSCAD convention (clockwise seen from outside) ...
    let cw: Vec<Vec<u32>> = vec![vec![0, 1, 4], vec![1, 2, 4], vec![2, 3, 4], vec![3, 0, 4], vec![1, 0, 3], vec![2, 1, 3]];
    let m = polyhedron(&pts, &cw, SRC).unwrap();
    close(valid(&m, SRC).volume, 16.0, 1e-12);
    // ... and the opposite both give an outward mesh
    let ccw: Vec<Vec<u32>> = cw.iter().map(|f| f.iter().rev().copied().collect()).collect();
    close(valid(&polyhedron(&pts, &ccw, SRC).unwrap(), SRC).volume, 16.0, 1e-12);
    // quad base, with an unused point and a duplicated point
    let mut pts2 = pts.to_vec();
    pts2.push([9.0, 9.0, 9.0]);
    pts2.push([2.0, 2.0, 3.0]); // same place as point 4
    let faces: Vec<Vec<u32>> = vec![vec![0, 1, 6], vec![1, 2, 4], vec![2, 3, 6], vec![3, 0, 4], vec![3, 2, 1, 0]];
    let m = polyhedron(&pts2, &faces, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!(s.verts, 5);
    close(s.volume, 16.0, 1e-12);

    // missing face: names the open edges
    let e = polyhedron(&pts, &cw[..5], SRC).unwrap_err();
    assert_eq!(e.kind, ErrorKind::OpenEdges);
    assert!(e.message.contains("open edge"), "{e}");
    assert!(e.message.contains("[4, 4, 0]"), "{e}");
    println!("{e}");
    // one face flipped: inconsistent winding
    let mut bad = cw.clone();
    bad[0].reverse();
    let e = polyhedron(&pts, &bad, SRC).unwrap_err();
    assert_eq!(e.kind, ErrorKind::OpenEdges);
    assert!(e.message.contains("same direction"), "{e}");
    // bad index, degenerate face, nothing
    assert!(polyhedron(&pts, &[vec![0, 1, 9]], SRC).unwrap_err().message.contains("point 9"));
    assert!(polyhedron(&pts, &[vec![0, 1, 1]], SRC).is_err());
    assert!(polyhedron(&pts, &[], SRC).is_err());

    // a face with points on one line (a cube whose top is a 6-gon with two edge midpoints)
    let cpts = [
        [0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 2.0, 0.0], [0.0, 2.0, 0.0],
        [0.0, 0.0, 2.0], [2.0, 0.0, 2.0], [2.0, 2.0, 2.0], [0.0, 2.0, 2.0],
        [1.0, 0.0, 2.0], [1.0, 2.0, 2.0],
    ];
    let cfaces: Vec<Vec<u32>> = vec![
        vec![0, 3, 2, 1],
        vec![4, 8, 5, 6, 9, 7],
        vec![0, 1, 5, 8, 4],
        vec![2, 3, 7, 9, 6],
        vec![1, 2, 6, 5],
        vec![3, 0, 4, 7],
    ];
    let m = polyhedron(&cpts, &cfaces, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!(s.verts, 10);
    close(s.volume, 8.0, 1e-12);

    // concave prism (L shape) given as two L-shaped n-gon caps and quad sides
    let l = [[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [4.0, 4.0], [4.0, 10.0], [0.0, 10.0]];
    let mut p3: Vec<[f64; 3]> = l.iter().map(|p| [p[0], p[1], 0.0]).collect();
    p3.extend(l.iter().map(|p| [p[0], p[1], 5.0]));
    let mut faces: Vec<Vec<u32>> = vec![(0..6).rev().collect(), (6..12).collect()];
    for i in 0..6u32 {
        let j = (i + 1) % 6;
        faces.push(vec![i, j, j + 6, i + 6]);
    }
    let m = polyhedron(&p3, &faces, SRC).unwrap();
    close(valid(&m, SRC).volume, 64.0 * 5.0, 1e-12);
    // the same prism tilted, so faces are not axis-aligned
    let tilted = rotate(&m, [33.0, 21.0, 70.0]).unwrap();
    let pts_t = tilted.verts.clone();
    let faces_t: Vec<Vec<u32>> = tilted.tris.iter().map(|t| t.to_vec()).collect();
    close(valid(&polyhedron(&pts_t, &faces_t, SRC).unwrap(), SRC).volume, 320.0, 1e-9);
}

#[test]
fn half_space() {
    let f = Frame::new([0.0, 0.0, 5.0], [0.0, 0.0, 0.0]).unwrap();
    let h = half(f, SRC).unwrap();
    assert!(HalfSpace::CUT_ONLY);
    assert!(h.contains([100.0, -3.0, 5.0]) && h.contains([0.0, 0.0, -1e9]) && !h.contains([0.0, 0.0, 5.1]));
    let bounds = [[-10.0, -20.0, -3.0], [40.0, 20.0, 30.0]];
    let m = h.cutting_box(bounds).unwrap();
    let s = valid(&m, SRC);
    assert_eq!(s.max[2], 5.0);
    for k in 0..2 {
        assert!(s.min[k] < bounds[0][k] - 10.0 && s.max[k] > bounds[1][k] + 10.0);
    }
    assert!(s.min[2] < bounds[0][2] - 10.0);

    // tilted plane: every corner of the bounds below the plane is inside the box
    let f = Frame::new([3.0, -2.0, 1.0], [35.0, -50.0, 10.0]).unwrap();
    let h = half(f, SRC).unwrap();
    let m = h.cutting_box(bounds).unwrap();
    let s = valid(&m, SRC);
    let (o, n) = h.plane();
    // top face lies in the plane: the highest vertices have height 0
    let top = m.verts.iter().map(|v| h.height(*v)).fold(f64::NEG_INFINITY, f64::max);
    assert!(top.abs() < 1e-9, "{top}");
    assert!((n[0] * n[0] + n[1] * n[1] + n[2] * n[2] - 1.0).abs() < 1e-12);
    assert_eq!(o, [3.0, -2.0, 1.0]);
    assert!(s.volume > 0.0);
    let mut bad = Frame::IDENTITY;
    bad.axes[2] = [0.0, 0.0, 2.0];
    assert!(half(bad, SRC).is_err());
}

#[test]
fn transforms() {
    let t = Tess::default();
    let base = cylinder(&CylinderParams::cone(6.0, 3.0, 1.0).round(0.3), &t, SRC).unwrap();
    let v0 = valid(&base, SRC).volume;

    let m = translate(&base, [5.0, -2.0, 1.0]).unwrap();
    let s = valid(&m, SRC);
    close(s.volume, v0, 1e-12);
    assert_eq!((s.min[2], s.max[2]), (1.0, 7.0));

    let m = rotate(&base, [90.0, 0.0, 0.0]).unwrap();
    let s = valid(&m, SRC);
    close(s.volume, v0, 1e-12);
    assert_eq!((s.min[1], s.max[1]), (-6.0, 0.0)); // exact quarter turn
    let m = rotate(&base, [17.0, -40.0, 123.0]).unwrap();
    close(valid(&m, SRC).volume, v0, 1e-12);
    let m = rotate_about(&base, 120.0, [1.0, 1.0, 1.0]).unwrap();
    close(valid(&m, SRC).volume, v0, 1e-12);
    assert!(rotate_about(&base, 120.0, [0.0; 3]).is_err());

    // mirror and negative scale flip the winding, so the volume stays positive
    for n in [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 2.0, -3.0]] {
        let m = mirror(&base, n).unwrap();
        close(valid(&m, SRC).volume, v0, 1e-12);
    }
    let m = mirror(&base, [0.0, 0.0, 2.0]).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.min[2], s.max[2]), (-6.0, 0.0));
    assert!(mirror(&base, [0.0; 3]).is_err());

    for (f, k) in [([2.0, 3.0, 0.5], 3.0), ([-1.0, 1.0, 1.0], 1.0), ([-2.0, -2.0, 1.0], 4.0), ([-1.0, -1.0, -1.0], 1.0)] {
        let m = scale(&base, f).unwrap();
        close(valid(&m, SRC).volume, v0 * k, 1e-12);
    }
    assert!(scale(&base, [1.0, 0.0, 1.0]).unwrap_err().message.contains("flatten"));
    assert!(scale(&base, [1.0, f64::NAN, 1.0]).is_err());

    // multmatrix: shear keeps volume, a mirroring matrix flips winding
    let m = multmatrix(&base, [[1.0, 0.5, 0.2, 3.0], [0.0, 1.0, 0.3, 0.0], [0.0, 0.0, 1.0, -1.0]]).unwrap();
    close(valid(&m, SRC).volume, v0, 1e-12);
    let m = multmatrix(&base, [[0.0, 1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]).unwrap();
    close(valid(&m, SRC).volume, v0, 1e-12);
    assert!(multmatrix(&base, [[1.0, 0.0, 0.0, 0.0], [2.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]).is_err());

    // frames
    let f = Frame::new([10.0, 0.0, 0.0], [0.0, 90.0, 0.0]).unwrap();
    assert_eq!(f.apply([0.0, 0.0, 1.0]), [11.0, 0.0, 0.0]);
    let m = place(&base, &f).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.min[0], s.max[0]), (10.0, 16.0));
    close(s.volume, v0, 1e-12);

    // composition order
    let a = Affine::translation([1.0, 0.0, 0.0]).then(&Affine::rotation_euler([0.0, 0.0, 90.0]));
    assert_eq!(a.apply([0.0, 0.0, 0.0]), [0.0, 1.0, 0.0]);
    // z_to maps Z onto the direction for awkward directions too
    for d in [[0.0, 0.0, -1.0], [1e-9, 0.0, -1.0], [1.0, 1.0, -1e6], [0.3, -0.4, 0.5], [0.0, 1.0, 0.0]] {
        let r = Affine::z_to(d).unwrap();
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2] as f64).sqrt();
        let z = r.apply_vector([0.0, 0.0, 1.0]);
        for k in 0..3 {
            assert!((z[k] - d[k] / len).abs() < 1e-12, "{d:?} -> {z:?}");
        }
        assert!((r.det() - 1.0).abs() < 1e-12);
    }
}
