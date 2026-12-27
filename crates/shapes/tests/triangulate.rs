mod common;
use common::*;
use reopenscad_shapes::*;
use std::time::Instant;

#[track_caller]
fn tri_ok(s: &Shape2D) -> usize {
    let t = triangulate(s).unwrap_or_else(|e| panic!("triangulate failed: {e}"));
    check_triangulation(s, &t).unwrap_or_else(|e| panic!("bad triangulation: {e}"));
    t.len()
}

#[test]
fn collinear_points() {
    // square with extra points on every side, and on the diagonal direction
    let mut pts = Vec::new();
    for i in 0..10 {
        pts.push([i as f64, 0.0]);
    }
    for i in 0..10 {
        pts.push([10.0, i as f64]);
    }
    for i in 0..10 {
        pts.push([10.0 - i as f64, 10.0]);
    }
    for i in 0..10 {
        pts.push([0.0, 10.0 - i as f64]);
    }
    let s = polygon(&pts, None).unwrap();
    assert_eq!(tri_ok(&s), 38);
    // triangle with midpoints
    let s = polygon(&[[0.0, 0.0], [2.0, 0.0], [4.0, 0.0], [2.0, 2.0], [0.0, 4.0], [0.0, 2.0]], None).unwrap();
    assert_eq!(tri_ok(&s), 4);
    // comb with collinear teeth tops and collinear valley floors
    let mut pts = vec![[0.0, 0.0], [41.0, 0.0]];
    for i in (0..20).rev() {
        let x = 2.0 * i as f64 + 1.0;
        pts.extend([[x + 1.0, 5.0], [x + 1.0, 9.0], [x, 9.0], [x, 5.0]]);
    }
    pts.push([0.0, 5.0]);
    let s = polygon(&pts, None).unwrap();
    tri_ok(&s);
    // collinear points in a hole and the outer boundary on the same lines
    let outer = vec![[0.0, 0.0], [5.0, 0.0], [10.0, 0.0], [10.0, 5.0], [10.0, 10.0], [5.0, 10.0], [0.0, 10.0], [0.0, 5.0]];
    let hole = vec![[3.0, 3.0], [3.0, 5.0], [3.0, 7.0], [5.0, 7.0], [7.0, 7.0], [7.0, 5.0], [7.0, 3.0], [5.0, 3.0]];
    let s = Shape2D::new(vec![outer, hole]).unwrap();
    assert_eq!(tri_ok(&s), 16);
}

#[test]
fn many_holes_grid() {
    let t = Tess::default();
    // 20 x 20 round holes in a plate: rightmost hole points share Y with the
    // leftmost points of their neighbours.
    let mut contours = vec![vec![[-5.0, -5.0], [205.0, -5.0], [205.0, 205.0], [-5.0, 205.0]]];
    let c = circle(3.0, &t).unwrap();
    for i in 0..20 {
        for j in 0..20 {
            contours.push(c.contours()[0].iter().map(|p| [p[0] + 10.0 * i as f64 + 5.0, p[1] + 10.0 * j as f64 + 5.0]).collect());
        }
    }
    let s = Shape2D::new(contours).unwrap();
    let start = Instant::now();
    let n = tri_ok(&s);
    println!("400 holes, {} points, {} triangles: {:?} (incl. check)", s.point_count(), n, start.elapsed());
    let start = Instant::now();
    let _ = triangulate(&s).unwrap();
    let dt = start.elapsed();
    println!("400 holes triangulate only: {dt:?}");
    assert!(dt.as_millis() < 2000, "triangulating 400 holes took {dt:?}");
}

#[test]
fn square_holes_touching_nothing_in_rows() {
    // axis-aligned square holes: lots of exactly collinear edges and
    // bridges along shared lines
    let mut contours = vec![vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]]];
    for i in 0..12 {
        for j in 0..12 {
            let (x, y) = (4.0 + 8.0 * i as f64, 4.0 + 8.0 * j as f64);
            contours.push(vec![[x, y], [x, y + 4.0], [x + 4.0, y + 4.0], [x + 4.0, y]]);
        }
    }
    let s = Shape2D::new(contours).unwrap();
    tri_ok(&s);
}

#[test]
fn nested_islands() {
    let t = Tess::default();
    let mut contours = Vec::new();
    for k in 0..9 {
        let r = 50.0 - 5.0 * k as f64;
        contours.push(circle(r, &t).unwrap().contours()[0].clone());
    }
    // a second, separate group
    contours.push(circle(3.0, &t).unwrap().contours()[0].iter().map(|p| [p[0] + 100.0, p[1]]).collect());
    let s = Shape2D::new(contours).unwrap();
    tri_ok(&s);
}

fn glyph_like(rng: &mut Rng, n: usize, cx: f64, cy: f64, r0: f64) -> Vec<[f64; 2]> {
    // star-shaped wobbly outline: radius varies smoothly plus noise
    let k1 = 2 + rng.below(5) as usize;
    let k2 = 7 + rng.below(9) as usize;
    let (a1, a2) = (rng.range(0.05, 0.3), rng.range(0.01, 0.1));
    let ph = rng.range(0.0, 6.25);
    (0..n)
        .map(|i| {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            let r = r0 * (1.0 + a1 * (k1 as f64 * a + ph).sin() + a2 * (k2 as f64 * a).cos() + 0.002 * rng.f());
            [cx + r * a.cos(), cy + r * a.sin()]
        })
        .collect()
}

#[test]
fn glyph_contours_thousands_of_points() {
    let mut rng = Rng::new(7);
    // one big outline of 6000 points with 30 holes of 200 points
    let mut contours = vec![glyph_like(&mut rng, 6000, 0.0, 0.0, 100.0)];
    for i in 0..30 {
        let a = i as f64 / 30.0 * std::f64::consts::TAU;
        let d = if i % 2 == 0 { 30.0 } else { 50.0 };
        contours.push(glyph_like(&mut rng, 200, d * a.cos(), d * a.sin(), 3.0));
    }
    let s = Shape2D::new(contours).unwrap();
    let start = Instant::now();
    let tris = triangulate(&s).unwrap();
    let dt = start.elapsed();
    println!("glyph-like: {} points, {} triangles in {dt:?}", s.point_count(), tris.len());
    check_triangulation(&s, &tris).unwrap();
    assert!(dt.as_millis() < 1500, "took {dt:?}");

    // a line of text: 200 separate small glyphs, some with holes
    let mut contours = Vec::new();
    for i in 0..200 {
        let (x, y) = (10.0 * (i % 40) as f64, 14.0 * (i / 40) as f64);
        contours.push(glyph_like(&mut rng, 120, x, y, 3.5));
        if i % 3 == 0 {
            contours.push(glyph_like(&mut rng, 60, x, y, 1.0));
        }
    }
    let s = Shape2D::new(contours).unwrap();
    let start = Instant::now();
    let tris = triangulate(&s).unwrap();
    println!("text-like: {} points, {} triangles in {:?}", s.point_count(), tris.len(), start.elapsed());
    check_triangulation(&s, &tris).unwrap();
}

#[test]
fn random_polygons() {
    let mut rng = Rng::new(42);
    for round in 0..400 {
        // random star-shaped polygon, sometimes on an integer grid so that
        // collinear and axis-aligned cases come up
        let n = 3 + rng.below(60) as usize;
        let snap = round % 3 == 0;
        let scale = rng.log(1e-3, 1e5);
        let mut pts: Vec<[f64; 2]> = Vec::new();
        let mut angles: Vec<f64> = (0..n).map(|_| rng.f()).collect();
        angles.sort_by(|a, b| a.total_cmp(b));
        for a in angles {
            let r = rng.range(0.2, 1.0);
            let (x, y) = (r * (a * std::f64::consts::TAU).cos(), r * (a * std::f64::consts::TAU).sin());
            if snap {
                pts.push([(x * 8.0).round() * scale, (y * 8.0).round() * scale]);
            } else {
                pts.push([x * scale, y * scale]);
            }
        }
        let s = match polygon(&pts, None) {
            Ok(s) => s,
            Err(_) => continue, // snapped polygons can be degenerate; that must be an error, not a panic
        };
        let t = triangulate(&s).unwrap_or_else(|e| panic!("round {round}: {e}\n{pts:?}"));
        check_triangulation(&s, &t).unwrap_or_else(|e| panic!("round {round}: {e}\n{pts:?}"));
    }
}

#[test]
fn random_holes() {
    let mut rng = Rng::new(99);
    for round in 0..60 {
        // random non-overlapping holes on a jittered grid inside a rounded plate
        let cells = 2 + rng.below(9) as usize;
        let pitch = rng.log(0.5, 50.0);
        let size = pitch * cells as f64;
        let t = Tess::default();
        let mut contours = square(&SquareParams::new([size, size]).r(pitch * 0.2), &t).unwrap().contours().to_vec();
        for i in 0..cells {
            for j in 0..cells {
                if rng.below(5) == 0 {
                    continue;
                }
                let (cx, cy) = (pitch * (i as f64 + 0.5), pitch * (j as f64 + 0.5));
                let r = pitch * rng.range(0.05, 0.3);
                let hole = match rng.below(4) {
                    0 => circle(r, &t).unwrap(),
                    1 => ngon(3 + rng.below(6) as u32, NgonSize::Diameter(2.0 * r)).unwrap(),
                    2 => square(&SquareParams::new([r, r * 1.2]).center(true), &t).unwrap(),
                    _ => slot([-r * 0.3, 0.0], [r * 0.3, 0.0], r, &t).unwrap(),
                };
                let jx = if round % 2 == 0 { 0.0 } else { pitch * rng.range(-0.1, 0.1) };
                contours.push(hole.contours()[0].iter().map(|p| [p[0] + cx + jx, p[1] + cy]).collect());
            }
        }
        let s = Shape2D::new(contours).unwrap();
        let tr = triangulate(&s).unwrap_or_else(|e| panic!("round {round}: {e}"));
        check_triangulation(&s, &tr).unwrap_or_else(|e| panic!("round {round}: {e}"));
    }
}

#[test]
fn spirals_and_pockets() {
    // a square spiral corridor: a long, winding, highly non-convex outline
    for turns in [3usize, 8, 25] {
        let mut outer: Vec<[f64; 2]> = Vec::new();
        let mut inner: Vec<[f64; 2]> = Vec::new();
        let (mut x, mut y) = (0.0f64, 0.0f64);
        let dirs = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
        let mut len = 4.0 * turns as f64 * 2.0 + 2.0;
        outer.push([x, y]);
        for k in 0..4 * turns {
            let d = dirs[k % 4];
            x += d[0] * len;
            y += d[1] * len;
            outer.push([x, y]);
            if k % 2 == 1 {
                len -= 2.0;
            } else if k > 0 {
                // nothing
            }
            if k % 2 == 0 && k > 0 {
                len -= 0.0;
            }
        }
        // offset the path to the left by 1 to make the corridor's other wall
        for i in (0..outer.len()).rev() {
            let p = outer[i];
            let din = if i > 0 { [p[0] - outer[i - 1][0], p[1] - outer[i - 1][1]] } else { [1.0, 0.0] };
            let dout = if i + 1 < outer.len() { [outer[i + 1][0] - p[0], outer[i + 1][1] - p[1]] } else { din };
            let n = |d: [f64; 2]| {
                let l = d[0].hypot(d[1]);
                [-d[1] / l, d[0] / l]
            };
            let (a, b) = (n(din), n(dout));
            let q = if i == 0 { [p[0] + a[0], p[1] + a[1]] } else { [p[0] + a[0] + b[0] * (if a == b { 0.0 } else { 1.0 }), p[1] + a[1] + b[1] * (if a == b { 0.0 } else { 1.0 })] };
            inner.push(q);
        }
        outer.extend(inner);
        let s = polygon(&outer, None).unwrap_or_else(|e| panic!("turns {turns}: {e}"));
        tri_ok(&s);
    }

    // holes hidden in pockets: the nearest outer vertex is behind a wall
    let outer = vec![
        [0.0, 0.0], [30.0, 0.0], [30.0, 30.0], [0.0, 30.0], [0.0, 16.0], [24.0, 16.0], [24.0, 26.0], [26.0, 26.0],
        [26.0, 4.0], [24.0, 4.0], [24.0, 14.0], [0.0, 14.0],
    ];
    let mut contours = vec![outer];
    for (x, y) in [(27.0, 14.5), (10.0, 20.0), (10.0, 5.0), (2.0, 28.0), (28.0, 1.0), (20.0, 12.5)] {
        contours.push(vec![[x, y], [x + 1.0, y], [x + 1.0, y + 1.0], [x, y + 1.0]]);
    }
    let s = Shape2D::new(contours).unwrap();
    tri_ok(&s);

    // a hole whose corner shares X and Y lines with many outer vertices, and
    // holes in a row bridged one to the next
    let mut contours = vec![vec![[0.0, 0.0], [10.0, 0.0], [20.0, 0.0], [20.0, 10.0], [20.0, 20.0], [10.0, 20.0], [0.0, 20.0], [0.0, 10.0]]];
    for i in 0..8 {
        let x = 1.0 + 2.25 * i as f64;
        contours.push(vec![[x, 10.0], [x + 1.0, 9.0], [x + 2.0, 10.0], [x + 1.0, 11.0]]);
    }
    let s = Shape2D::new(contours).unwrap();
    tri_ok(&s);
}

#[test]
fn two_thousand_holes() {
    let t = Tess::with_fn(24);
    let mut contours = vec![vec![[-5.0, -5.0], [455.0, -5.0], [455.0, 405.0], [-5.0, 405.0]]];
    let c = ngon(6, NgonSize::Flats(6.0)).unwrap();
    let r = circle(3.0, &t).unwrap();
    for i in 0..50 {
        for j in 0..40 {
            let (x, y) = (9.0 * i as f64 + if j % 2 == 0 { 0.0 } else { 4.5 }, 10.0 * j as f64);
            let src = if (i + j) % 3 == 0 { &r } else { &c };
            contours.push(src.contours()[0].iter().map(|p| [p[0] + x, p[1] + y]).collect());
        }
    }
    let s = Shape2D::new(contours).unwrap();
    let start = Instant::now();
    let tris = triangulate(&s).unwrap();
    let dt = start.elapsed();
    println!("2000 holes, {} points, {} triangles in {dt:?}", s.point_count(), tris.len());
    check_triangulation(&s, &tris).unwrap();
    assert!(dt.as_millis() < 3000, "took {dt:?}");
}
