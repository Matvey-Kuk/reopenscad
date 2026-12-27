mod common;
use common::*;
use reopenscad_shapes::*;
use std::f64::consts::PI;
use std::time::Instant;

fn grid(rows: usize, cols: usize, f: impl Fn(f64, f64) -> [f64; 3]) -> Vec<Vec<[f64; 3]>> {
    (0..rows).map(|i| (0..cols).map(|j| f(i as f64 / (rows - 1) as f64, j as f64 / (cols - 1) as f64)).collect()).collect()
}

#[test]
fn patches() {
    let t = Tess::default();
    // flat: a plate, exactly, on the +Z side
    let flat = grid(3, 4, |u, v| [20.0 * u, 30.0 * v, 0.0]);
    let m = patch(&flat, 2.0, &t, 7).unwrap();
    let s = valid(&m, 7);
    close(s.volume, 20.0 * 30.0 * 2.0, 1e-12);
    assert_eq!((s.min, s.max), ([0.0, 0.0, 0.0], [20.0, 30.0, 2.0]));
    let m = patch(&flat, -2.0, &t, 7).unwrap();
    assert_eq!(valid(&m, 7).min[2], -2.0);
    // part of a cylinder of radius 50 (axis along Y), thickened outward and inward
    let (r, half, long) = (50.0, 0.5f64, 40.0);
    let cyl = grid(9, 3, |u, v| {
        let a = -half + 2.0 * half * u;
        [r * a.sin(), long * v, r * a.cos()]
    });
    for th in [3.0, -3.0, 20.0, -20.0] {
        let t0 = Instant::now();
        let m = patch(&cyl, th, &t, 7).unwrap();
        let took = t0.elapsed();
        let s = valid(&m, 7);
        assert!(self_intersections(&m).is_empty());
        let exact = half * ((r + th).powi(2) - r * r).abs() * long;
        assert!((s.volume / exact - 1.0).abs() < 2e-3, "{th}: {} {exact}", s.volume);
        // passes through every grid point
        for p in cyl.iter().flatten() {
            assert!(m.verts.contains(p));
        }
        // the far face is at r + th from the axis
        let far = m.verts.iter().map(|v| v[0].hypot(v[2])).fold(if th > 0.0 { 0.0 } else { f64::MAX }, |a: f64, b| if th > 0.0 { a.max(b) } else { a.min(b) });
        assert!((far - (r + th)).abs() < 0.03, "{far}");
        println!("patch 9x3 on a cylinder, thickness {th}: {} triangles in {took:?}", s.tris);
    }
    // thicker than the radius on the hollow side: refused, with the radius
    let e = patch(&cyl, -55.0, &t, 7).unwrap_err();
    assert!(e.message.contains("radius of curvature (50") || e.message.contains("radius of curvature (49.9"), "{e}");
    assert!(patch(&cyl, 55.0, &t, 7).is_ok());
    // a dome (part of a sphere): doubly curved
    let dome = grid(7, 7, |u, v| {
        let (a, b) = (-0.5 + u, -0.5 + v);
        [30.0 * a.sin() * b.cos(), 30.0 * b.sin(), 30.0 * a.cos() * b.cos()]
    });
    let m = patch(&dome, 2.0, &Tess::with_fe(0.005), 7).unwrap();
    let s = valid(&m, 7);
    // shell of a sphere over the solid angle of the patch: (R2^3 - R1^3)/3 * omega, omega = 1 * 2 sin(0.5)
    let exact = (32.0f64.powi(3) - 30.0f64.powi(3)) / 3.0 * 2.0 * 0.5f64.sin();
    assert!((s.volume / exact - 1.0).abs() < 3e-3, "{} {exact}", s.volume);
    assert!(patch(&dome, -31.0, &t, 7).unwrap_err().message.contains("radius of curvature"));
    // 2 x 2: a bilinear twisted sheet
    let saddle = vec![vec![[0.0, 0.0, 0.0], [0.0, 10.0, 3.0]], vec![[10.0, 0.0, 3.0], [10.0, 10.0, 0.0]]];
    valid(&patch(&saddle, 1.0, &t, 7).unwrap(), 7);
    // random bumpy grids: a valid solid or a clear refusal
    let mut rng = Rng::new(21);
    let (mut built, mut refused, mut tris) = (0, 0, 0);
    let t0 = Instant::now();
    for _ in 0..150 {
        let (rows, cols) = (2 + rng.below(6) as usize, 2 + rng.below(6) as usize);
        let bump = rng.range(0.0, 6.0);
        let g: Vec<Vec<[f64; 3]>> = (0..rows).map(|i| (0..cols).map(|j| [10.0 * i as f64 + rng.range(-2.0, 2.0), 10.0 * j as f64 + rng.range(-2.0, 2.0), rng.range(-bump, bump)]).collect()).collect();
        let th = rng.range(0.3, 4.0) * if rng.below(2) == 0 { 1.0 } else { -1.0 };
        match patch(&g, th, &t, 7) {
            Ok(m) => {
                let s = valid(&m, 7);
                tris += s.tris;
                for p in g.iter().flatten() {
                    assert!(m.verts.contains(p));
                }
                built += 1;
            }
            Err(e) => {
                assert!(e.message.contains("radius of curvature") || e.message.contains("folds") || e.message.contains("crosses itself"), "{e}");
                refused += 1;
            }
        }
    }
    println!("random patches: {built} built ({tris} triangles), {refused} refused as too thick, {:?}", t0.elapsed());
    assert!(built > 40 && refused > 5);
    // $fn sets the steps per grid cell
    let m = patch(&cyl, 3.0, &Tess::with_fn(16), 7).unwrap();
    assert_eq!(m.tris.len(), 2 * (2 * (8 * 4) * (2 * 4)) + 2 * 2 * (8 * 4 + 2 * 4));
    // errors
    assert!(patch(&cyl, 0.0, &t, 7).unwrap_err().message.contains("must not be 0"));
    assert!(patch(&[vec![[0.0; 3], [1.0, 0.0, 0.0]]], 1.0, &t, 7).unwrap_err().message.contains("2 x 2"));
    let ragged = vec![vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]], vec![[1.0, 0.0, 0.0]]];
    assert!(patch(&ragged, 1.0, &t, 7).unwrap_err().message.contains("row 2 has 1"));
    let same = vec![vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]], vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]]];
    assert!(patch(&same, 1.0, &t, 7).unwrap_err().message.contains("the same"));
    // a grid that curls right round onto itself
    let curl = grid(13, 2, |u, v| {
        let a = 2.2 * PI * u;
        [20.0 * a.cos(), 10.0 * v, 20.0 * a.sin()]
    });
    assert!(patch(&curl, 1.0, &t, 7).unwrap_err().message.contains("crosses itself"));
}

#[test]
fn wraps() {
    let t = Tess::default();
    // a part that reaches through the axis of the bend folds over itself: refused, not returned
    let deep = translate(&cube(&CubeParams::new([20.0, 10.0, 14.0]), &t, 2).unwrap(), [-10.0, 0.0, -12.0]).unwrap();
    let e = wrap(&deep, 20.0, &t).unwrap_err();
    println!("wrap through the axis: {e}");
    // a flat bar becomes part of a ring
    let (l, h, th) = (60.0, 10.0, 3.0);
    let bar = translate(&cube(&CubeParams::new([l, h, th]), &t, 2).unwrap(), [-l / 2.0, 0.0, 0.0]).unwrap();
    for d in [40.0, 25.0, 200.0] {
        let r = d / 2.0;
        let m = wrap(&bar, d, &t).unwrap();
        let s = valid(&m, 2);
        assert!(self_intersections(&m).is_empty());
        // true volume of the ring segment = flat volume * (1 + centre height / r); facets lose a little
        let exact = l * h * th * (1.0 + th / 2.0 / r);
        let n = t.segments(r + th) as f64;
        let loss = 1.0 - (2.0 * PI / n).sin() / (2.0 * PI / n);
        assert!(s.volume <= exact * (1.0 + 1e-12) && s.volume >= exact * (1.0 - 1.01 * loss), "{d}: {} {exact} {loss}", s.volume);
        assert_eq!((s.min[2], s.max[2]), (0.0, h));
        // every vertex between the two radii; no edge wider than one facet
        for v in &m.verts {
            let rho = v[0].hypot(v[1]);
            assert!(rho > r - 1e-9 && rho < r + th + 1e-9);
        }
        let step = 2.0 * PI / n;
        for tr in &m.tris {
            let a: Vec<f64> = tr.iter().map(|i| m.verts[*i as usize]).map(|v| v[0].atan2(-v[1])).collect();
            let span = a.iter().cloned().fold(f64::MIN, f64::max) - a.iter().cloned().fold(f64::MAX, f64::min);
            assert!(span <= step * (1.0 + 1e-9), "{span} {step}");
        }
        // x = 0 is at the front, +x to the right seen from outside
        assert!(m.verts.iter().any(|v| v[0].abs() < 1e-12 && (v[1] + r).abs() < 1e-12));
        let small = wrap(&translate(&cube(&CubeParams::new([1.0, 1.0, 1.0]), &t, 2).unwrap(), [1.0, 0.0, 0.0]).unwrap(), d, &t).unwrap();
        assert!(small.verts.iter().all(|v| v[0] > 0.0 && v[1] < 0.0));
    }
    // nearly all the way round is fine, all the way is refused, and so is more
    let around = PI * 40.0;
    let ring = |len: f64| translate(&cube(&CubeParams::new([len, 5.0, 2.0]), &t, 2).unwrap(), [-len / 2.0, 0.0, 0.0]).unwrap();
    valid(&wrap(&ring(around - 0.5), 40.0, &t).unwrap(), 2);
    assert!(wrap(&ring(around), 40.0, &t).unwrap_err().message.contains("face on face"));
    assert!(wrap(&ring(around + 5.0), 40.0, &t).unwrap_err().message.contains("overlap itself"));
    let deep = translate(&ring(20.0), [0.0, 0.0, -20.0]).unwrap();
    assert!(wrap(&deep, 40.0, &t).unwrap_err().message.contains("axis"));
    assert!(wrap(&ring(10.0), 0.0, &t).is_err());
    assert!(wrap(&Mesh::default(), 10.0, &t).unwrap().is_empty());
    // curved things too: a sphere and a torus lying on the surface
    let ball = translate(&sphere(6.0, &t, 2).unwrap(), [3.0, 10.0, 2.0]).unwrap();
    let m = wrap(&ball, 30.0, &t).unwrap();
    close(valid(&m, 2).volume, ball.volume() * (1.0 + 2.0 / 15.0), 2e-3);

    // ---- a label on a bottle ----
    let f = Fonts::bundled_only();
    let label2 = text(&TextParams::new("ReOpenSCAD 42").size(8.0).halign(HAlign::Center).font("Liberation Sans:style=Bold"), &f, &t).unwrap();
    let flat = translate(&linear_extrude(&label2, &LinearExtrudeParams::new(1.5), &t, 2).unwrap(), [0.0, 8.0, -0.6]).unwrap();
    let t0 = Instant::now();
    let bent = wrap(&flat, 50.0, &t).unwrap();
    let took = t0.elapsed();
    let s = valid(&bent, 2);
    println!("label of {} triangles wrapped on d = 50: {} triangles in {took:?}", flat.tris.len(), s.tris);
    let t0 = Instant::now();
    assert!(self_intersections(&bent).is_empty());
    println!("of which the self-intersection test: {:?}", t0.elapsed());
    close(s.volume, flat.volume() * (1.0 + 0.15 / 25.0), 2e-3);
    assert!(s.min[1] < -24.0 && s.min[2] > 5.0 && s.max[2] < 18.0, "{:?} {:?}", s.min, s.max);
    let bottle = cylinder(&CylinderParams::new(24.0, 25.0), &t, 1).unwrap();
    let t0 = Instant::now();
    let both = reopenscad_geom::boolean(&bottle, &bent, reopenscad_geom::Op::Union).unwrap();
    println!("union with the bottle: {} triangles in {:?}", both.tris.len(), t0.elapsed());
    both.validate().unwrap();
    assert!(both.volume() > bottle.volume() && both.volume() < bottle.volume() + bent.volume());
    assert!(both.src.contains(&1) && both.src.contains(&2));
    // engraved instead
    let cutter = wrap(&translate(&flat, [0.0, 0.0, -0.5]).unwrap(), 50.0, &t).unwrap();
    let cut = reopenscad_geom::boolean(&bottle, &cutter, reopenscad_geom::Op::Difference).unwrap();
    cut.validate().unwrap();
    assert!(cut.volume() < bottle.volume());
    // a knurl-like grip: many small pyramids in a strip
    let mut strip = Vec::new();
    for i in 0..30 {
        let p = polyhedron(&[[0.0, 0.0, -0.2], [3.0, 0.0, -0.2], [3.0, 3.0, -0.2], [0.0, 3.0, -0.2], [1.5, 1.5, 1.2]], &[vec![0, 3, 2, 1], vec![0, 1, 4], vec![1, 2, 4], vec![2, 3, 4], vec![3, 0, 4]], 2).unwrap();
        strip.push(wrap(&translate(&p, [-48.0 + 3.2 * i as f64, 2.0, 0.0]).unwrap(), 32.0, &t).unwrap());
    }
    for m in &strip {
        valid(m, 2);
    }
}
