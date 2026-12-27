//! Property tests: wide random parameter sweeps. Every call must return
//! either a mesh that passes the strict checker or a clear error.

mod common;
use common::*;
use reopenscad_shapes::*;
use std::f64::consts::PI;

const SRC: u32 = 9;

fn random_tess(rng: &mut Rng, scale: f64) -> Tess {
    match rng.below(4) {
        // the default 0.02 mm only where it stays affordable in a sweep
        0 if scale < 30.0 => Tess::default(),
        1 => Tess::with_fn(3 + rng.below(40) as u32),
        // error budget relative to the size, so huge and tiny shapes stay affordable
        _ => Tess::with_fe(scale * rng.log(1e-3, 0.3)),
    }
}

/// Fraction in [0, 1] that often hits the ends exactly.
fn frac(rng: &mut Rng) -> f64 {
    match rng.below(6) {
        0 => 1.0,
        1 => 0.0,
        2 => 0.5,
        _ => rng.f(),
    }
}

#[track_caller]
fn must_be_valid(what: &str, r: Result<Mesh>) -> Stats {
    match r {
        Ok(m) => match check_mesh(&m, SRC) {
            Ok(s) => s,
            Err(e) => panic!("{what}: invalid mesh: {e}"),
        },
        Err(e) => panic!("{what}: unexpected error: {e}"),
    }
}

#[test]
fn sweep_cube() {
    let mut rng = Rng::new(1);
    for i in 0..1500 {
        let scale = rng.log(1e-3, 1e5);
        let size = [scale * rng.log(0.01, 1.0), scale * rng.log(0.01, 1.0), scale * rng.log(0.01, 1.0)];
        let size = if i % 7 == 0 { [size[0], size[0], size[2]] } else if i % 11 == 0 { [size[0]; 3] } else { size };
        let min = size[0].min(size[1]).min(size[2]);
        let e = min / 2.0 * frac(&mut rng);
        let t = random_tess(&mut rng, min);
        let mut p = CubeParams::new(size).center(rng.below(2) == 0);
        let round = rng.below(2) == 0;
        if round {
            p.round = e;
        } else {
            p.chamfer = e;
        }
        let what = format!("cube {p:?} {t:?}");
        let s = must_be_valid(&what, cube(&p, &t, SRC));
        let full = size[0] * size[1] * size[2];
        assert!(s.volume <= full * (1.0 + 1e-12), "{what}");
        for k in 0..3 {
            let (lo, hi) = if p.center { (-size[k] / 2.0, size[k] / 2.0) } else { (0.0, size[k]) };
            assert_eq!((s.min[k], s.max[k]), (lo, hi), "{what}");
        }
        if !round {
            let (w, l, iz) = (size[0] - 2.0 * e, size[1] - 2.0 * e, size[2] / 2.0 - e);
            let want = 2.0 * iz * (size[0] * size[1] - 2.0 * e * e) + 2.0 * (w * l * e + (w + l) * e * e + 2.0 / 3.0 * e * e * e);
            close(s.volume, want, 1e-9);
        } else if t.fn_.is_none() {
            let (a, b, c) = (size[0] - 2.0 * e, size[1] - 2.0 * e, size[2] - 2.0 * e);
            let want = a * b * c + 2.0 * e * (a * b + b * c + a * c) + PI * e * e * (a + b + c) + 4.0 / 3.0 * PI * e * e * e;
            // the 45-degree step cap can make facets finer than fe asks, never coarser
            assert!(s.volume <= want * (1.0 + 1e-9) && s.volume >= want - s.area * t.fe * (1.0 + 1e-9), "{what}: {} vs {want}", s.volume);
        }
        // over the limit: an error, not a mesh
        let mut bad = p;
        if round {
            bad.round = min / 2.0 * 1.01;
        } else {
            bad.chamfer = min / 2.0 * 1.01;
        }
        assert!(cube(&bad, &t, SRC).is_err(), "{what}");
    }
}

#[test]
fn sweep_revolved() {
    let mut rng = Rng::new(2);
    for _ in 0..1500 {
        let r = rng.log(1e-3, 1e5);
        let t = random_tess(&mut rng, r);
        let fe_bound = |k: f64| if t.fn_.is_none() { k * t.fe / r } else { 1.0 };

        let what = format!("sphere r={r} {t:?}");
        let s = must_be_valid(&what, sphere(r, &t, SRC));
        let want = 4.0 / 3.0 * PI * r.powi(3);
        assert!(s.volume <= want && s.volume >= want - s.area * t.fe.max(if t.fn_.is_some() { r } else { 0.0 }), "{what}");
        for k in 0..3 {
            if t.fn_.map_or(true, |n| n % 4 == 0) {
                assert_eq!((s.min[k], s.max[k]), (-r, r), "{what}");
            }
        }

        let minor = r * rng.log(0.01, 1.0);
        let minor = if rng.below(8) == 0 { r } else { minor };
        let what = format!("torus {r} {minor} {t:?}");
        let s = must_be_valid(&what, torus(&TorusParams { major_r: r, minor_r: minor }, &t, SRC));
        let want = 2.0 * PI * PI * r * minor * minor;
        assert!(s.volume <= want * (1.0 + 1e-12), "{what}");
        if t.fn_.is_none() {
            assert!(s.volume >= want - s.area * t.fe, "{what}: {} vs {want}", s.volume);
        }

        // cylinder / cone with rims
        let h = r * rng.log(0.01, 100.0);
        let r2 = match rng.below(4) {
            0 => r,
            1 => 0.0,
            _ => r * rng.log(0.01, 3.0),
        };
        let (ra, rb) = if rng.below(2) == 0 { (r, r2) } else { (r2, r) };
        let mut p = CylinderParams::cone(h, ra, rb);
        p.span = Span::Z { h, center: rng.below(2) == 0 };
        let plain = must_be_valid(&format!("cylinder {p:?} {t:?}"), cylinder(&p, &t, SRC));
        let n = t.segments(ra.max(rb));
        let (a1, a2) = (ngon_area(ra, n), ngon_area(rb, n));
        close(plain.volume, h / 3.0 * (a1 + a2 + (a1 * a2).sqrt()), 1e-9);
        let exact = PI * h / 3.0 * (ra * ra + rb * rb + ra * rb);
        under(plain.volume, exact, fe_bound(2.0).min(1.0));

        // largest rim treatment that fits a straight cylinder: min(r, h/2)
        if ra == rb {
            let limit = ra.min(h / 2.0);
            let e = limit * frac(&mut rng);
            let mut q = p;
            let round = rng.below(2) == 0;
            if round {
                q.round = [e, e];
            } else {
                q.chamfer = [e, e];
            }
            let what = format!("cylinder {q:?} {t:?}");
            let s = must_be_valid(&what, cylinder(&q, &t, SRC));
            assert!(s.volume <= exact * (1.0 + 1e-12), "{what}");
            let lo = if matches!(p.span, Span::Z { center: true, .. }) { -h / 2.0 } else { 0.0 };
            assert!((s.min[2] - lo).abs() <= h * 1e-12 && (s.max[2] - lo - h).abs() <= h * 1e-12, "{what}");
            let mut bad = q;
            if round {
                bad.round = [limit * 1.01; 2];
            } else {
                bad.chamfer = [limit * 1.01; 2];
            }
            assert!(cylinder(&bad, &t, SRC).is_err(), "{what}");
        } else {
            // cone: small treatments always fit
            let slant = (h * h + (ra - rb) * (ra - rb)).sqrt();
            let e = 0.2 * slant.min(ra.max(rb)).min(if ra.min(rb) > 0.0 { ra.min(rb) } else { f64::INFINITY }) * rng.f();
            let mut q = p;
            if rng.below(2) == 0 {
                q.round = [e, e];
            } else {
                q.chamfer = [e, e];
            }
            let what = format!("cone {q:?} {t:?}");
            // On a flat cone the rim angle is so acute or obtuse that even a
            // small radius needs more of the edges than there is: that must
            // be the "does not fit" error, anything else a valid mesh.
            match cylinder(&q, &t, SRC) {
                Ok(m) => {
                    let s = check_mesh(&m, SRC).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert!(s.volume <= exact * (1.0 + 1e-12), "{what}");
                }
                Err(e) => {
                    assert!(e.kind == ErrorKind::Parameter && e.message.contains("does not fit"), "{what}: {e}")
                }
            }
        }

        // between two random points
        let from = [rng.range(-1.0, 1.0) * r, rng.range(-1.0, 1.0) * r, rng.range(-1.0, 1.0) * r];
        let dir = match rng.below(5) {
            0 => [0.0, 0.0, -1.0],
            1 => [1.0, 0.0, 0.0],
            2 => [1e-9, 0.0, -1.0],
            _ => [rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)],
        };
        let to = [from[0] + dir[0] * h, from[1] + dir[1] * h, from[2] + dir[2] * h];
        let len = (0..3).map(|k| (to[k] - from[k]).powi(2)).sum::<f64>().sqrt();
        if len > 0.0 {
            let what = format!("cylinder between {from:?} {to:?} r={r} {t:?}");
            let s = must_be_valid(&what, cylinder(&CylinderParams::between(from, to, r), &t, SRC));
            close(s.volume, ngon_area(r, t.segments(r)) * len, 1e-9);
            let what = format!("capsule {from:?} {to:?} r={r} {t:?}");
            let s = must_be_valid(&what, capsule(from, to, r, &t, SRC));
            let want = PI * r * r * len + 4.0 / 3.0 * PI * r.powi(3);
            assert!(s.volume <= want * (1.0 + 1e-12), "{what}");
            if t.fn_.is_none() {
                assert!(s.volume >= want - s.area * t.fe, "{what}");
            }
        }

        let wall = r * rng.log(1e-3, 0.999);
        let what = format!("tube r={r} wall={wall} h={h} {t:?}");
        let s = must_be_valid(&what, tube(&TubeParams { r, wall, span: Span::Z { h, center: false } }, &t, SRC));
        let n = t.segments(r);
        close(s.volume, (ngon_area(r, n) - ngon_area(r - wall, n)) * h, 1e-7);
    }
}

fn random_shape(rng: &mut Rng, t: &Tess, s: f64) -> Shape2D {
    let base = match rng.below(7) {
        0 => square(&SquareParams::new([s, s * rng.range(0.3, 1.0)]).center(true), t).unwrap(),
        1 => {
            let h = s * rng.range(0.3, 1.0);
            let lim = s.min(h) / 2.0;
            let mut p = SquareParams::new([s, h]).center(true);
            for k in 0..4 {
                let e = lim * frac(rng);
                if rng.below(2) == 0 {
                    p.r[k] = e;
                } else {
                    p.chamfer[k] = e;
                }
            }
            square(&p, t).unwrap()
        }
        2 => circle(s / 2.0, t).unwrap(),
        3 => ellipse([s / 2.0, s * rng.range(0.1, 0.5)], t).unwrap(),
        4 => ngon(3 + rng.below(9) as u32, NgonSize::Diameter(s)).unwrap(),
        5 => slot([-s * 0.3, 0.0], [s * 0.3, s * rng.range(-0.2, 0.2)], s * 0.3, t).unwrap(),
        _ => sector(&SectorParams { r: s / 2.0, start: rng.range(0.0, 360.0), angle: rng.range(20.0, 340.0) }, t).unwrap(),
    };
    base
}

#[test]
fn sweep_2d_generators() {
    let mut rng = Rng::new(3);
    for _ in 0..1500 {
        let s = rng.log(1e-3, 1e5);
        let t = random_tess(&mut rng, s);
        let shape = random_shape(&mut rng, &t, s);
        shape.validate().unwrap_or_else(|e| panic!("{e}: {shape:?}"));
        assert!(shape.area() > 0.0);
        let tris = triangulate(&shape).unwrap_or_else(|e| panic!("{e}: {shape:?}"));
        check_triangulation(&shape, &tris).unwrap_or_else(|e| panic!("{e}: {shape:?}"));
    }
}

#[test]
fn sweep_linear_extrude() {
    let mut rng = Rng::new(4);
    let (mut ok, mut limited) = (0, 0);
    for _ in 0..1500 {
        let s = rng.log(1e-3, 1e5);
        let t = random_tess(&mut rng, s);
        let mut shape = random_shape(&mut rng, &t, s);
        // sometimes punch a hole in the middle of the convex shapes
        if rng.below(3) == 0 {
            let hole = circle(s * 0.03, &t).unwrap();
            let mut c = shape.contours().to_vec();
            c.push(hole.contours()[0].clone());
            if let Ok(with_hole) = Shape2D::new(c) {
                if with_hole.area() < shape.area() {
                    shape = with_hole;
                }
            }
        }
        let h = s * rng.log(0.01, 10.0);
        let mut p = LinearExtrudeParams::new(h).center(rng.below(2) == 0);
        let e = [s.min(h) * 0.2 * frac(&mut rng), s.min(h) * 0.2 * frac(&mut rng)];
        match rng.below(4) {
            0 => p.chamfer = e,
            1 => p.fillet = e,
            2 => p.chamfer = [-e[0], e[1]],
            _ => {}
        }
        if rng.below(4) == 0 {
            p.twist = rng.range(-200.0, 200.0);
            p.slices = Some(1 + rng.below(12) as u32);
        }
        if rng.below(4) == 0 {
            p.scale = [rng.range(0.2, 2.0), rng.range(0.2, 2.0)];
            if rng.below(2) == 0 {
                p.scale[1] = p.scale[0];
            }
        }
        let what = format!("linear_extrude {p:?} {t:?} on {} points", shape.point_count());
        match linear_extrude(&shape, &p, &t, SRC) {
            Ok(m) => {
                let st = check_mesh(&m, SRC).unwrap_or_else(|e| panic!("{what}: {e}\n{shape:?}"));
                let lo = if p.center { -h / 2.0 } else { 0.0 };
                // a rim treatment as wide as the shape may leave the end a little short
                let slack = if p.chamfer != [0.0; 2] || p.fillet != [0.0; 2] { s.min(h) * 0.2 } else { 0.0 } + h * 1e-12;
                assert!(st.min[2] >= lo - h * 1e-12 && st.min[2] <= lo + slack, "{what}");
                assert!(st.max[2] <= lo + h + h * 1e-12 && st.max[2] >= lo + h - slack, "{what}");
                ok += 1;
            }
            Err(e) => {
                // only the documented limit may refuse, and only with a rim treatment
                assert_eq!(e.kind, ErrorKind::Limit, "{what}: {e}");
                assert!(p.chamfer != [0.0; 2] || p.fillet != [0.0; 2], "{what}: {e}");
                limited += 1;
            }
        }
    }
    println!("linear_extrude sweep: {ok} meshes, {limited} refused (no thickness under the rim treatment)");
    assert!(ok > 1000);
}

#[test]
fn sweep_rotate_extrude() {
    let mut rng = Rng::new(5);
    for _ in 0..1000 {
        let s = rng.log(1e-3, 1e5);
        let t = random_tess(&mut rng, s);
        let shape = random_shape(&mut rng, &t, s);
        let b = shape.bounds().unwrap();
        // move it to the right of the axis: clear of it, or touching it exactly
        let gap = match rng.below(3) {
            0 => 0.0,
            _ => s * rng.log(1e-3, 10.0),
        };
        let shape = shape.translated([gap - b[0][0], rng.range(-1.0, 1.0) * s]).unwrap();
        let angle = match rng.below(4) {
            0 => 360.0,
            1 => rng.pick(&[90.0, 180.0, 270.0, -90.0]),
            _ => rng.range(-359.0, 359.0),
        };
        if angle == 0.0 {
            continue;
        }
        let p = RotateExtrudeParams { angle, start: if rng.below(2) == 0 { 0.0 } else { rng.range(-180.0, 180.0) } };
        let what = format!("rotate_extrude {p:?} {t:?} gap={gap}");
        let m = rotate_extrude(&shape, &p, &t, SRC).unwrap_or_else(|e| panic!("{what}: {e}\n{shape:?}"));
        let st = check_mesh(&m, SRC).unwrap_or_else(|e| panic!("{what}: {e}\n{shape:?}"));
        // Pappus bound: never more than the exact solid
        let sweep = angle.abs().min(360.0).to_radians();
        let max_r = shape.bounds().unwrap()[1][0];
        assert!(st.volume <= sweep * max_r * shape.area() * (1.0 + 1e-9), "{what}");
    }
}

#[test]
fn sweep_transforms() {
    let mut rng = Rng::new(6);
    let t = Tess::default();
    let base = cube(&CubeParams::new([3.0, 4.0, 5.0]).round(1.0), &t, SRC).unwrap();
    let v0 = valid(&base, SRC).volume;
    for _ in 0..500 {
        let mut m = base.clone();
        let mut k = 1.0;
        for _ in 0..(1 + rng.below(5)) {
            m = match rng.below(5) {
                0 => translate(&m, [rng.range(-9.0, 9.0), rng.range(-9.0, 9.0), rng.range(-9.0, 9.0)]).unwrap(),
                1 => rotate(&m, [rng.range(-360.0, 360.0), rng.pick(&[0.0, 90.0, 180.0, 33.0]), rng.range(-360.0, 360.0)]).unwrap(),
                2 => {
                    let f = [rng.pick(&[-2.0, -1.0, 0.5, 1.0, 3.0]), rng.pick(&[-1.0, 1.0, 2.0]), rng.pick(&[-0.5, 1.0])];
                    k *= (f[0] * f[1] * f[2] as f64).abs();
                    scale(&m, f).unwrap()
                }
                3 => mirror(&m, [rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(0.1, 1.0)]).unwrap(),
                _ => place(&m, &Frame::new([1.0, 2.0, 3.0], [rng.range(-180.0, 180.0), 0.0, 45.0]).unwrap()).unwrap(),
            };
        }
        close(valid(&m, SRC).volume, v0 * k, 1e-9);
    }
}

#[test]
fn deterministic() {
    let t = Tess::default();
    let a = cube(&CubeParams::new([3.0, 4.0, 5.0]).round(1.0), &t, SRC).unwrap();
    let b = cube(&CubeParams::new([3.0, 4.0, 5.0]).round(1.0), &t, SRC).unwrap();
    assert_eq!(a, b);
    let s = square(&SquareParams::new([30.0, 20.0]).r(4.0), &t).unwrap();
    let mut c = s.contours().to_vec();
    for i in 0..5 {
        c.push(circle(1.0, &t).unwrap().contours()[0].iter().map(|p| [p[0] + 5.0 + 4.0 * i as f64, p[1] + 8.0]).collect());
    }
    let s = Shape2D::new(c).unwrap();
    let p = LinearExtrudeParams::new(5.0).fillet(0.5, 0.5);
    assert_eq!(linear_extrude(&s, &p, &t, SRC).unwrap(), linear_extrude(&s, &p, &t, SRC).unwrap());
}
