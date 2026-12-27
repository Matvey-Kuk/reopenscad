mod common;
use common::*;
use reopenscad_shapes::shape2d::{point_in_contour, Side};
use reopenscad_shapes::*;
use std::time::Instant;

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Shape2D {
    polygon(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]], None).unwrap()
}

#[track_caller]
fn ok(s: &Shape2D) -> f64 {
    s.validate().unwrap_or_else(|e| panic!("invalid result: {e}\n{s:?}"));
    if !s.is_empty() {
        let t = triangulate(s).unwrap_or_else(|e| panic!("triangulate: {e}\n{s:?}"));
        check_triangulation(s, &t).unwrap_or_else(|e| panic!("triangulation: {e}\n{s:?}"));
    }
    s.area()
}

fn inside(s: &Shape2D, p: [f64; 2]) -> Option<bool> {
    let mut n = 0;
    for c in s.contours() {
        match point_in_contour(p, c) {
            Side::Boundary => return None,
            Side::Inside => n += 1,
            Side::Outside => {}
        }
    }
    Some(n % 2 == 1)
}

#[test]
fn basic_cases() {
    let a = rect(0.0, 0.0, 10.0, 10.0);
    let b = rect(5.0, 5.0, 15.0, 15.0);
    assert_eq!(ok(&union(&a, &b).unwrap()), 175.0);
    assert_eq!(ok(&intersection(&a, &b).unwrap()), 25.0);
    assert_eq!(ok(&difference(&a, &b).unwrap()), 75.0);
    assert_eq!(ok(&xor(&a, &b).unwrap()), 150.0);
    assert_eq!(union(&a, &b).unwrap().contours().len(), 1);
    assert_eq!(union(&a, &b).unwrap().contours()[0].len(), 8);

    // disjoint
    let c = rect(20.0, 0.0, 30.0, 10.0);
    let u = union(&a, &c).unwrap();
    assert_eq!((ok(&u), u.contours().len()), (200.0, 2));
    assert!(intersection(&a, &c).unwrap().is_empty());
    assert_eq!(difference(&a, &c).unwrap().area(), 100.0);
    // contained
    let d = rect(2.0, 2.0, 4.0, 4.0);
    assert_eq!(ok(&union(&a, &d).unwrap()), 100.0);
    assert_eq!(ok(&intersection(&a, &d).unwrap()), 4.0);
    let h = difference(&a, &d).unwrap();
    assert_eq!((ok(&h), h.contours().len()), (96.0, 2));
    assert!(difference(&d, &a).unwrap().is_empty());
    // identical
    assert_eq!(ok(&union(&a, &a).unwrap()), 100.0);
    assert_eq!(ok(&intersection(&a, &a).unwrap()), 100.0);
    assert!(difference(&a, &a).unwrap().is_empty());
    assert!(xor(&a, &a).unwrap().is_empty());
    // empty operands
    let e = Shape2D::default();
    assert_eq!(union(&a, &e).unwrap(), a);
    assert_eq!(difference(&a, &e).unwrap(), a);
    assert!(intersection(&a, &e).unwrap().is_empty());
}

#[test]
fn touching_and_coincident() {
    let a = rect(0.0, 0.0, 10.0, 10.0);
    // two squares sharing a whole edge: one outline with 4 corners
    let b = rect(10.0, 0.0, 20.0, 10.0);
    let u = union(&a, &b).unwrap();
    assert_eq!(ok(&u), 200.0);
    assert_eq!(u.contours().len(), 1);
    assert_eq!(u.contours()[0].len(), 4);
    assert!(intersection(&a, &b).unwrap().is_empty());
    assert_eq!(difference(&a, &b).unwrap().area(), 100.0);
    // sharing part of an edge
    let b = rect(10.0, 3.0, 20.0, 6.0);
    let u = union(&a, &b).unwrap();
    assert_eq!((ok(&u), u.contours().len(), u.contours()[0].len()), (130.0, 1, 8));
    // a hole flush with an edge opens it: a notch
    let n = difference(&a, &rect(0.0, 3.0, 4.0, 6.0)).unwrap();
    assert_eq!((ok(&n), n.contours().len(), n.contours()[0].len()), (88.0, 1, 8));
    // cut flush with a corner
    let n = difference(&a, &rect(0.0, 0.0, 4.0, 4.0)).unwrap();
    assert_eq!((ok(&n), n.contours()[0].len()), (84.0, 6));
    // cut all the way across: two pieces
    let n = difference(&a, &rect(-1.0, 4.0, 11.0, 6.0)).unwrap();
    assert_eq!((ok(&n), n.contours().len()), (80.0, 2));
    let n = difference(&a, &rect(0.0, 4.0, 10.0, 6.0)).unwrap();
    assert_eq!((ok(&n), n.contours().len()), (80.0, 2));

    // sharing only a corner: two outlines touching at a vertex
    let b = rect(10.0, 10.0, 20.0, 20.0);
    let u = union(&a, &b).unwrap();
    assert_eq!((ok(&u), u.contours().len()), (200.0, 2));
    // a hole touching the outer boundary at one vertex: one loop through it twice
    let diamond = polygon(&[[0.0, 5.0], [3.0, 2.0], [6.0, 5.0], [3.0, 8.0]], None).unwrap();
    let n = difference(&a, &diamond).unwrap();
    assert_eq!((ok(&n), n.contours().len()), (82.0, 1));
    // two holes touching each other at a vertex
    let d2 = polygon(&[[2.0, 5.0], [4.0, 3.0], [6.0, 5.0], [4.0, 7.0]], None).unwrap();
    let d3 = polygon(&[[6.0, 5.0], [7.0, 4.0], [8.0, 5.0], [7.0, 6.0]], None).unwrap();
    let n = difference(&difference(&a, &d2).unwrap(), &d3).unwrap();
    assert_eq!((ok(&n), n.contours().len()), (90.0, 2));
    // and extruding such a shape still gives a closed solid
    let m = linear_extrude(&n, &LinearExtrudeParams::new(2.0), &Tess::default(), 1).unwrap();
    m.validate().unwrap();
    assert!((m.volume() - 180.0).abs() < 1e-9);

    // T-junctions and collinear overlaps of edges
    let b = rect(5.0, 10.0, 15.0, 20.0);
    let u = union(&a, &b).unwrap();
    assert_eq!((ok(&u), u.contours().len(), u.contours()[0].len()), (200.0, 1, 8));
    // n-ary: a 10 x 10 checkerboard of unit squares, then the other colour
    let mut black = Vec::new();
    let mut white = Vec::new();
    for i in 0..10 {
        for j in 0..10 {
            let r = rect(i as f64, j as f64, i as f64 + 1.0, j as f64 + 1.0);
            if (i + j) % 2 == 0 { black.push(r) } else { white.push(r) }
        }
    }
    let b = union_all(&black.iter().collect::<Vec<_>>()).unwrap();
    assert_eq!(ok(&b), 50.0);
    let w = union_all(&white.iter().collect::<Vec<_>>()).unwrap();
    let all = union(&b, &w).unwrap();
    assert_eq!((ok(&all), all.contours().len(), all.contours()[0].len()), (100.0, 1, 4));
    assert!(intersection(&b, &w).unwrap().is_empty());
}

#[test]
fn resolve_messy_loops() {
    // bow tie: two triangles
    let s = resolve(&[vec![[0.0, 0.0], [4.0, 4.0], [4.0, 0.0], [0.0, 4.0]]], FillRule::NonZero).unwrap();
    assert_eq!((ok(&s), s.contours().len()), (8.0, 2));
    // overlapping loops of opposite direction
    let a = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    let mut b: Vec<[f64; 2]> = a.iter().map(|p| [p[0] + 5.0, p[1] + 5.0]).collect();
    b.reverse();
    let s = resolve(&[a.clone(), b.clone()], FillRule::NonZero).unwrap();
    assert_eq!(ok(&s), 150.0);
    let s = resolve(&[a.clone(), b.clone()], FillRule::EvenOdd).unwrap();
    assert_eq!(ok(&s), 150.0);
    let s = resolve(&[a.clone(), b], FillRule::Positive).unwrap();
    assert_eq!(ok(&s), 75.0);
    // the same loop twice, a zero-width spike, a repeated point
    let s = resolve(&[a.clone(), a.clone()], FillRule::NonZero).unwrap();
    assert_eq!((ok(&s), s.contours()[0].len()), (100.0, 4));
    assert!(resolve(&[a.clone(), a.clone()], FillRule::EvenOdd).unwrap().is_empty());
    let spike = vec![[0.0, 0.0], [10.0, 0.0], [15.0, 0.0], [10.0, 0.0], [10.0, 10.0], [10.0, 10.0], [0.0, 10.0]];
    let s = resolve(&[spike], FillRule::NonZero).unwrap();
    assert_eq!((ok(&s), s.contours()[0].len()), (100.0, 4));
    // pentagram: non-zero fills the middle, even-odd does not
    let star: Vec<[f64; 2]> = (0..5).map(|k| {
        let a = (k * 2) as f64 * std::f64::consts::TAU / 5.0;
        [10.0 * a.cos(), 10.0 * a.sin()]
    }).collect();
    let nz = resolve(&[star.clone()], FillRule::NonZero).unwrap();
    let eo = resolve(&[star], FillRule::EvenOdd).unwrap();
    assert!(ok(&nz) > ok(&eo));
    assert_eq!((nz.contours().len(), eo.contours().len()), (1, 5));
}

fn random_poly(rng: &mut Rng, grid: bool) -> Shape2D {
    loop {
        let n = 3 + rng.below(8) as usize;
        let (cx, cy) = (rng.range(-4.0, 4.0), rng.range(-4.0, 4.0));
        let mut angles: Vec<f64> = (0..n).map(|_| rng.f()).collect();
        angles.sort_by(|a, b| a.total_cmp(b));
        let pts: Vec<[f64; 2]> = angles
            .iter()
            .map(|a| {
                let r = rng.range(1.0, 6.0);
                let (x, y) = (cx + r * (a * std::f64::consts::TAU).cos(), cy + r * (a * std::f64::consts::TAU).sin());
                if grid { [x.round(), y.round()] } else { [x, y] }
            })
            .collect();
        if let Ok(s) = polygon(&pts, None) {
            return s;
        }
    }
}

fn check_pair(a: &Shape2D, b: &Shape2D, rng: &mut Rng, what: &str) {
    let u = union(a, b).unwrap_or_else(|e| panic!("{what}: union: {e}\n{a:?}\n{b:?}"));
    let i = intersection(a, b).unwrap_or_else(|e| panic!("{what}: intersection: {e}"));
    let d = difference(a, b).unwrap_or_else(|e| panic!("{what}: difference: {e}"));
    let x = xor(a, b).unwrap_or_else(|e| panic!("{what}: xor: {e}"));
    for (name, s) in [("union", &u), ("intersection", &i), ("difference", &d), ("xor", &x)] {
        if let Err(e) = s.validate() {
            panic!("{what}: {name} invalid: {e}\nA={a:?}\nB={b:?}\nR={s:?}");
        }
        if !s.is_empty() {
            let t = triangulate(s).unwrap_or_else(|e| panic!("{what}: {name} triangulate: {e}\nA={a:?}\nB={b:?}\nR={s:?}"));
            check_triangulation(s, &t).unwrap_or_else(|e| panic!("{what}: {name} triangulation: {e}\nA={a:?}\nB={b:?}\nR={s:?}"));
        }
    }
    let (aa, ab) = (a.area(), b.area());
    let tol = 1e-9 * (aa + ab).max(1.0);
    assert!((aa + ab - u.area() - i.area()).abs() <= tol, "{what}: A+B != U+I: {aa} {ab} {} {}\nA={a:?}\nB={b:?}", u.area(), i.area());
    assert!((aa - d.area() - i.area()).abs() <= tol, "{what}: A != D+I");
    assert!((u.area() - i.area() - x.area()).abs() <= tol, "{what}: U-I != X");
    // point membership
    let bb = u.bounds().unwrap_or([[0.0, 0.0], [1.0, 1.0]]);
    for _ in 0..12 {
        let p = [rng.range(bb[0][0] - 0.5, bb[1][0] + 0.5), rng.range(bb[0][1] - 0.5, bb[1][1] + 0.5)];
        let (Some(ia), Some(ib)) = (inside(a, p), inside(b, p)) else { continue };
        // skip points within rounding distance of an input edge
        let near = a.contours().iter().chain(b.contours()).any(|c| {
            (0..c.len()).any(|k| {
                let (s, e) = (c[k], c[(k + 1) % c.len()]);
                let (dx, dy) = (e[0] - s[0], e[1] - s[1]);
                let t = (((p[0] - s[0]) * dx + (p[1] - s[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                ((s[0] + t * dx - p[0]).hypot(s[1] + t * dy - p[1])) < 1e-7
            })
        });
        if near {
            continue;
        }
        for (name, s, want) in [("union", &u, ia || ib), ("intersection", &i, ia && ib), ("difference", &d, ia && !ib), ("xor", &x, ia != ib)] {
            if let Some(got) = inside(s, p) {
                assert_eq!(got, want, "{what}: {name} membership of {p:?}\nA={a:?}\nB={b:?}\nR={s:?}");
            }
        }
    }
}

#[test]
fn fuzz_random_pairs() {
    let mut rng = Rng::new(11);
    for round in 0..30000 {
        let grid = round % 2 == 0; // integer grid: shared vertices, collinear overlaps, T-junctions
        let a = random_poly(&mut rng, grid);
        let b = random_poly(&mut rng, grid);
        check_pair(&a, &b, &mut rng, &format!("round {round}"));
    }
}

#[test]
fn fuzz_near_coincident() {
    let mut rng = Rng::new(12);
    for round in 0..20000 {
        let a = random_poly(&mut rng, round % 3 == 0);
        // B is A (or a rotation-free transform of it) moved by a tiny amount
        let eps = match rng.below(6) {
            0 => 0.0,
            1 => f64::EPSILON * 4.0,
            2 => 1e-15,
            3 => 1e-12,
            4 => 1e-9,
            _ => rng.log(1e-16, 1e-6),
        };
        let b = match rng.below(4) {
            0 => a.translated([eps, 0.0]).unwrap(),
            1 => a.translated([eps * rng.range(-1.0, 1.0), eps * rng.range(-1.0, 1.0)]).unwrap(),
            2 => a.scaled([1.0 + eps, 1.0 - eps]).unwrap(),
            _ => {
                // jitter every vertex independently
                let pts: Vec<[f64; 2]> = a.contours()[0].iter().map(|p| [p[0] + eps * rng.range(-1.0, 1.0), p[1] + eps * rng.range(-1.0, 1.0)]).collect();
                match polygon(&pts, None) { Ok(s) => s, Err(_) => continue }
            }
        };
        check_pair(&a, &b, &mut rng, &format!("near round {round} eps {eps:e}"));
    }
}

#[test]
fn fuzz_chained() {
    // results fed back in: shapes with holes, touching vertices, many pieces
    let mut rng = Rng::new(13);
    for round in 0..1500 {
        let grid = round % 2 == 0;
        let mut acc = random_poly(&mut rng, grid);
        for step in 0..6 {
            let b = random_poly(&mut rng, grid);
            let next = match rng.below(4) {
                0 => union(&acc, &b),
                1 => difference(&acc, &b),
                2 => xor(&acc, &b),
                _ => intersection(&acc, &union(&b, &random_poly(&mut rng, grid)).unwrap()),
            }
            .unwrap_or_else(|e| panic!("round {round} step {step}: {e}"));
            check_pair(&acc, &b, &mut rng, &format!("chain {round}/{step}"));
            if next.is_empty() {
                break;
            }
            acc = next;
        }
    }
}

#[test]
fn glyph_scale_speed() {
    let t = Tess::default();
    let mut rng = Rng::new(5);
    // 200 glyph-like blobs of 150 points, neighbours overlapping slightly
    let mut shapes = Vec::new();
    for i in 0..200 {
        let (x, y) = (6.0 * (i % 40) as f64, 14.0 * (i / 40) as f64);
        let k = 3 + rng.below(4);
        let pts: Vec<[f64; 2]> = (0..150)
            .map(|j| {
                let a = j as f64 / 150.0 * std::f64::consts::TAU;
                let r = 3.3 * (1.0 + 0.2 * (k as f64 * a).sin());
                [x + r * a.cos(), y + r * a.sin()]
            })
            .collect();
        shapes.push(polygon(&pts, None).unwrap());
    }
    let refs: Vec<&Shape2D> = shapes.iter().collect();
    let start = Instant::now();
    let u = union_all(&refs).unwrap();
    let dt = start.elapsed();
    println!("union of 200 overlapping glyph-like outlines, 30000 points: {dt:?}, {} contours", u.contours().len());
    ok(&u);
    assert!(dt.as_millis() < 100, "{dt:?}");
    // and the same without any overlap
    let spaced: Vec<Shape2D> = shapes.iter().enumerate().map(|(i, s)| s.translated([3.0 * (i % 40) as f64, 0.0]).unwrap()).collect();
    let refs: Vec<&Shape2D> = spaced.iter().collect();
    let start = Instant::now();
    let u = union_all(&refs).unwrap();
    println!("union of 200 separate glyph-like outlines, 30000 points: {:?}", start.elapsed());
    assert_eq!(u.contours().len(), 200);
    let _ = t;
}
