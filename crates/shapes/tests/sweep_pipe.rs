mod common;
use common::*;
use reopenscad_shapes::*;
use std::f64::consts::PI;
use std::time::Instant;

fn rect(w: f64, h: f64) -> Shape2D {
    square(&SquareParams::new([w, h]).center(true), &Tess::default()).unwrap()
}

#[test]
fn self_intersection_test() {
    let t = Tess::with_fn(16);
    let a = cube(&CubeParams::new([4.0, 4.0, 4.0]), &t, 1).unwrap();
    assert!(self_intersections(&a).is_empty());
    assert!(self_intersections(&sphere(5.0, &Tess::default(), 1).unwrap()).is_empty());
    assert!(self_intersections(&torus(&TorusParams { major_r: 10.0, minor_r: 3.0 }, &t, 1).unwrap()).is_empty());
    // two cubes in one mesh: apart, overlapping, touching by a face, by a corner
    let both = |v: [f64; 3]| {
        let b = translate(&a, v).unwrap();
        let mut m = a.clone();
        let base = m.verts.len() as u32;
        m.verts.extend(&b.verts);
        m.tris.extend(b.tris.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
        m.src.extend(&b.src);
        m
    };
    assert!(self_intersections(&both([5.0, 0.0, 0.0])).is_empty());
    assert!(!self_intersections(&both([2.0, 1.0, 1.0])).is_empty());
    assert!(!self_intersections(&both([4.0, 0.0, 0.0])).is_empty());
    // touching in one corner that both have as a vertex is a shared corner, not a crossing
    assert!(self_intersections(&both([4.0, 4.0, 4.0])).is_empty());
    assert!(!self_intersections(&both([4.0, 1.0, 1.0])).is_empty());
    assert_eq!(self_intersections_up_to(&both([2.0, 1.0, 1.0]), 3).len(), 3);
    // results of the exact boolean do not cross themselves
    let u = reopenscad_geom::boolean(&a, &translate(&sphere(3.0, &t, 1).unwrap(), [4.0, 4.0, 4.0]).unwrap(), reopenscad_geom::Op::Union).unwrap();
    assert!(self_intersections(&u).is_empty());
    // a twisted extrusion never crosses itself, however hard it is twisted
    let star = polygon(&[[10.0, 0.0], [2.0, 2.0], [0.0, 10.0], [-2.0, 2.0], [-10.0, 0.0], [-2.0, -2.0], [0.0, -10.0], [2.0, -2.0]], None).unwrap();
    let tw = linear_extrude(&star, &LinearExtrudeParams::new(20.0).twist(720.0), &Tess::default(), 1).unwrap();
    let t0 = Instant::now();
    assert!(self_intersections(&tw).is_empty());
    println!("self_intersections on a twisted extrusion of {} triangles: {:?}", tw.tris.len(), t0.elapsed());
    let big = sphere(50.0, &Tess::with_fe(0.002), 1).unwrap();
    let t0 = Instant::now();
    assert!(self_intersections(&big).is_empty());
    println!("self_intersections on a sphere of {} triangles: {:?}", big.tris.len(), t0.elapsed());
}

#[test]
fn sweeps() {
    let t = Tess::default();
    // straight up: a prism, profile as drawn
    let p = rect(4.0, 2.0);
    let m = sweep(&Path3::new(vec![[0.0, 0.0, 0.0], [0.0, 0.0, 10.0]], false), &p, &t, 3).unwrap();
    let s = valid(&m, 3);
    assert_eq!((s.volume, s.min, s.max, s.tris), (80.0, [-2.0, -1.0, 0.0], [2.0, 1.0, 10.0], 12));
    // an L with a mitred corner: volume is area times path length (profile centred on the path)
    let m = sweep(&Path3::new(vec![[0.0, 0.0, 0.0], [0.0, 0.0, 10.0], [10.0, 0.0, 10.0]], false), &p, &t, 3).unwrap();
    close(valid(&m, 3).volume, 8.0 * 20.0, 1e-12);
    // random polylines with gentle corners and several profiles, holes included
    let ring = difference(&circle(1.0, &Tess::with_fn(16)).unwrap(), &circle(0.6, &Tess::with_fn(12)).unwrap()).unwrap();
    let off = rect(1.0, 0.6).translated([0.2, 0.1]).unwrap();
    let mut rng = Rng::new(11);
    let (mut built, mut refused) = (0, 0);
    for round in 0..300 {
        let n = 2 + rng.below(8) as usize;
        let mut pts = vec![[0.0, 0.0, 0.0]];
        let mut dir = [0.0, 0.0, 1.0];
        for _ in 1..n {
            let d = [dir[0] + rng.range(-0.9, 0.9), dir[1] + rng.range(-0.9, 0.9), dir[2] + rng.range(-0.9, 0.9)];
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            dir = [d[0] / l, d[1] / l, d[2] / l];
            let step = rng.range(6.0, 15.0);
            let last = pts[pts.len() - 1];
            pts.push([last[0] + dir[0] * step, last[1] + dir[1] * step, last[2] + dir[2] * step]);
        }
        let prof = [&p, &ring, &off][round % 3];
        let path = Path3::new(pts, false);
        match sweep(&path, prof, &t, 3) {
            Ok(m) => {
                let s = valid(&m, 3);
                assert!(self_intersections(&m).is_empty());
                if round % 3 != 2 {
                    close(s.volume, prof.area() * path.length(), 1e-9);
                }
                built += 1;
            }
            Err(e) => {
                assert!(e.message.contains("crosses itself") || e.message.contains("folds over"), "{e}");
                refused += 1;
            }
        }
    }
    println!("random open sweeps: {built} built, {refused} refused as crossing");
    assert!(built > 200);
    // closed paths: a square frame, and a path out of plane whose frame comes back turned
    let sq = Path3::from_points2(&[[0.0, 0.0], [30.0, 0.0], [30.0, 20.0], [0.0, 20.0]], true);
    let m = sweep(&sq, &p, &t, 3).unwrap();
    close(valid(&m, 3).volume, 8.0 * 100.0, 1e-12);
    let bent = Path3::new(vec![[0.0, 0.0, 0.0], [30.0, 0.0, 0.0], [30.0, 20.0, 8.0], [15.0, 30.0, 12.0], [0.0, 20.0, 5.0]], true);
    let m = sweep(&bent, &p, &t, 3).unwrap();
    let s = valid(&m, 3);
    assert!(self_intersections(&m).is_empty());
    assert!((s.volume / (8.0 * bent.length()) - 1.0).abs() < 0.01, "{}", s.volume / (8.0 * bent.length()));
    // an outline as a path, rounded corner
    let o = Outline::new(vec![OutlineItem::Point([0.0, 0.0]), OutlineItem::Corner { p: [40.0, 0.0], treat: Corner::Round(8.0) }, OutlineItem::Point([40.0, 30.0])], false).resolve(&t).unwrap();
    let path = Path3::from_outline(&o);
    let m = sweep(&path, &circle(2.0, &Tess::with_fn(24)).unwrap(), &t, 3).unwrap();
    close(valid(&m, 3).volume, ngon_area(2.0, 24) * path.length(), 1e-9);
    // errors
    let e = sweep(&Path3::new(vec![[0.0, 0.0, 0.0], [0.0, 0.0, 10.0], [0.0, 0.0, 5.0]], false), &p, &t, 3).unwrap_err();
    assert!(e.message.contains("straight back at path point 2"), "{e}");
    let e = sweep(&Path3::new(vec![[0.0, 0.0, 0.0], [0.0, 0.0, 10.0], [1.0, 0.0, 9.5], [10.0, 0.0, 9.0]], false), &rect(8.0, 2.0), &t, 3).unwrap_err();
    assert!(e.message.contains("folds over itself at path point"), "{e}");
    // a path that comes back through itself
    let e = sweep(&Path3::new(vec![[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 20.0, 0.0], [10.0, 20.0, 0.0], [10.0, -10.0, 0.0]], false), &p, &t, 3).unwrap_err();
    assert!(e.message.contains("crosses itself"), "{e}");
    assert!(sweep(&Path3::new(vec![[0.0; 3]], false), &p, &t, 3).is_err());
    assert!(sweep(&sq, &Shape2D::default(), &t, 3).is_err());
}

#[test]
fn helix_springs() {
    let t = Tess::default();
    // a spring of round wire: volume by Pappus on the helix length
    let wire = circle(1.0, &Tess::with_fn(16)).unwrap();
    for (d, pitch, turns) in [(20.0, 5.0, 4.0), (20.0, 5.0, 0.3), (8.0, 2.5, 10.5), (20.0, 5.0, -3.0), (30.0, -4.0, 2.25)] {
        let h = helix(d, pitch, turns, &t).unwrap();
        let t0 = Instant::now();
        let m = sweep(&h, &wire, &t, 3).unwrap();
        let took = t0.elapsed();
        let s = valid(&m, 3);
        let true_len = ((PI * d).powi(2) + pitch * pitch).sqrt() * f64::abs(turns);
        // inscribed: a little short of the true length, never over
        let ratio = s.volume / (ngon_area(1.0, 16) * true_len);
        assert!(ratio <= 1.0 + 1e-9 && ratio > 0.985, "{d} {pitch} {turns}: {ratio}");
        assert!(((s.max[2] - s.min[2]) - (f64::abs(pitch * turns) + 2.0)).abs() < 0.1);
        println!("spring d={d} pitch={pitch} turns={turns}: {} triangles in {took:?}", s.tris);
    }
    // a square wire stays square to the axis: the outer faces stay at a constant radius
    let h = helix(20.0, 6.0, 3.0, &t).unwrap();
    let m = sweep(&h, &rect(2.0, 4.0), &t, 3).unwrap();
    valid(&m, 3);
    let (mut lo, mut hi) = (f64::MAX, 0.0f64);
    for v in &m.verts {
        let r = v[0].hypot(v[1]);
        lo = lo.min(r);
        hi = hi.max(r);
    }
    assert!((lo - 9.0).abs() < 0.02 && (hi - 11.0).abs() < 0.02, "{lo} {hi}");
    // too tight: wire thicker than the pitch
    let e = sweep(&helix(20.0, 1.5, 3.0, &t).unwrap(), &wire, &t, 3).unwrap_err();
    assert!(e.message.contains("crosses itself"), "{e}");
    // wire reaching the axis folds
    let e = sweep(&helix(3.0, 0.5, 0.5, &t).unwrap(), &circle(2.0, &Tess::with_fn(16)).unwrap(), &t, 3).unwrap_err();
    assert!(e.message.contains("folds over") || e.message.contains("crosses itself"), "{e}");
    assert!(helix(0.0, 1.0, 1.0, &t).is_err() && helix(5.0, 1.0, 0.0, &t).is_err());
}

#[test]
fn pipes() {
    let t = Tess::default();
    // straight bar and tube
    let m = pipe(&PipeParams::new(vec![[0.0, 0.0, 0.0], [0.0, 0.0, 30.0]], 8.0), &t, 5).unwrap();
    let n = t.segments(4.0);
    close(valid(&m, 5).volume, ngon_area(4.0, n) * 30.0, 1e-12);
    let m = pipe(&PipeParams::new(vec![[0.0, 0.0, 0.0], [0.0, 0.0, 30.0]], 8.0).wall(1.0), &t, 5).unwrap();
    close(valid(&m, 5).volume, (ngon_area(4.0, n) - ngon_area(3.0, n)) * 30.0, 1e-12);
    // one right-angle bend: two straights and a quarter torus
    let pts = vec![[0.0, 0.0, 0.0], [40.0, 0.0, 0.0], [40.0, 30.0, 0.0]];
    for (bend, wall) in [(12.0, None), (5.0, Some(1.5)), (4.2, None), (0.0, Some(1.0)), (30.0, None)] {
        let mut p = PipeParams::new(pts.clone(), 8.0).bend(bend);
        if let Some(w) = wall {
            p = p.wall(w);
        }
        let m = pipe(&p, &t, 5).unwrap();
        let s = valid(&m, 5);
        assert!(self_intersections(&m).is_empty());
        let area = PI * (16.0 - wall.map_or(0.0, |w: f64| (4.0 - w).powi(2)));
        let true_len = 70.0 - 2.0 * bend + PI / 2.0 * bend;
        // inscribed facets: under the true volume by less than 1 %
        assert!(s.volume < area * true_len && s.volume > area * true_len * 0.99, "bend {bend}: {} {}", s.volume, area * true_len);
        // exactly: profile area times the length of the centre line as built
        let line = pipe_path(&pts, bend, 8.0, &t).unwrap();
        let built: f64 = line.windows(2).map(|w| ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2) + (w[1][2] - w[0][2]).powi(2)).sqrt()).sum();
        let prof = ngon_area(4.0, n) - wall.map_or(0.0, |w| ngon_area(4.0 - w, n));
        close(s.volume, prof * built, 1e-9);
    }
    // default bend = d
    let a = pipe(&PipeParams::new(pts.clone(), 8.0), &t, 5).unwrap();
    let b = pipe(&PipeParams::new(pts.clone(), 8.0).bend(8.0), &t, 5).unwrap();
    assert_eq!(a, b);
    // random 3D runs
    let mut rng = Rng::new(3);
    let (mut built, mut refused) = (0, 0);
    let t0 = Instant::now();
    let mut tris = 0;
    for _ in 0..200 {
        let n = 3 + rng.below(6) as usize;
        let mut p = vec![[0.0; 3]];
        for _ in 1..n {
            let l = p[p.len() - 1];
            p.push([l[0] + rng.range(-30.0, 30.0), l[1] + rng.range(-30.0, 30.0), l[2] + rng.range(5.0, 30.0)]);
        }
        let d = rng.range(2.0, 8.0);
        let mut pp = PipeParams::new(p, d).bend(rng.range(0.6, 3.0) * d);
        if rng.below(2) == 0 {
            pp = pp.wall(d * rng.range(0.05, 0.45));
        }
        match pipe(&pp, &t, 5) {
            Ok(m) => {
                tris += valid(&m, 5).tris;
                built += 1;
            }
            Err(e) => {
                assert!(e.message.contains("does not fit at point") || e.message.contains("crosses itself") || e.message.contains("too tight") || e.message.contains("folds over"), "{e}");
                refused += 1;
            }
        }
    }
    println!("random pipes: {built} built ({tris} triangles), {refused} refused, {:?}", t0.elapsed());
    assert!(built > 60);
    // errors name the corner
    let e = pipe(&PipeParams::new(vec![[0.0, 0.0, 0.0], [40.0, 0.0, 0.0], [40.0, 10.0, 0.0], [80.0, 10.0, 0.0]], 4.0).bend(8.0), &t, 5).unwrap_err();
    assert!(e.message.contains("does not fit at point 2") && e.message.contains("largest bend that fits is about 5"), "{e}");
    let e = pipe(&PipeParams::new(pts.clone(), 8.0).bend(3.0), &t, 5).unwrap_err();
    assert!(e.message.contains("too tight"), "{e}");
    let e = pipe(&PipeParams::new(pts.clone(), 8.0).wall(4.0), &t, 5).unwrap_err();
    assert!(e.message.contains("wall"), "{e}");
    // a pipe run through itself
    let e = pipe(&PipeParams::new(vec![[0.0, 0.0, 0.0], [40.0, 0.0, 0.0], [40.0, 40.0, 0.0], [20.0, 40.0, 0.0], [20.0, -20.0, 0.0]], 4.0), &t, 5).unwrap_err();
    assert!(e.message.contains("crosses itself"), "{e}");
    assert!(pipe(&PipeParams::new(vec![[0.0; 3]], 4.0), &t, 5).is_err());
}

#[test]
fn spline_paths() {
    // finer $fe gives more points, never fewer, and passes through the given points
    let pts = [[0.0, 0.0, 0.0], [20.0, 0.0, 5.0], [30.0, 15.0, 10.0], [30.0, 40.0, 10.0], [10.0, 50.0, 0.0]];
    let mut last = 0;
    for fe in [0.5, 0.1, 0.02, 0.004] {
        let p = spline_path(&pts, false, &Tess::with_fe(fe)).unwrap();
        assert!(p.points.len() > last && !p.closed);
        last = p.points.len();
        for q in &pts {
            assert!(p.points.contains(q));
        }
        // halving every leg moves the path by less than $fe: the legs are fine enough
        let fine = spline_path(&pts, false, &Tess::with_fe(fe / 64.0)).unwrap();
        let worst = fine
            .points
            .iter()
            .map(|f| {
                p.points
                    .windows(2)
                    .map(|w| {
                        let (d, v) = ([w[1][0] - w[0][0], w[1][1] - w[0][1], w[1][2] - w[0][2]], [f[0] - w[0][0], f[1] - w[0][1], f[2] - w[0][2]]);
                        let t = ((v[0] * d[0] + v[1] * d[1] + v[2] * d[2]) / (d[0] * d[0] + d[1] * d[1] + d[2] * d[2])).clamp(0.0, 1.0);
                        ((v[0] - t * d[0]).powi(2) + (v[1] - t * d[1]).powi(2) + (v[2] - t * d[2]).powi(2)).sqrt()
                    })
                    .fold(f64::INFINITY, f64::min)
            })
            .fold(0.0, f64::max);
        println!("spline path, $fe {fe}: {} points, worst error {worst:.5}", p.points.len());
        assert!(worst <= fe * 1.2, "{worst} {fe}");
    }
    // $fn: a quarter of it per span
    assert_eq!(spline_path(&pts, false, &Tess::with_fn(16)).unwrap().points.len(), 4 * 4 + 1);
    assert_eq!(spline_path(&pts, true, &Tess::with_fn(16)).unwrap().points.len(), 5 * 4);
    // two points: a straight leg
    assert_eq!(spline_path(&pts[..2], false, &Tess::default()).unwrap().points.len(), 2);
    // a handle swept along it, and a closed ring
    let t = Tess::default();
    let m = sweep(&spline_path(&pts, false, &t).unwrap(), &circle(2.0, &t).unwrap(), &t, 1).unwrap();
    let s = valid(&m, 1);
    let path = spline_path(&pts, false, &t).unwrap();
    assert!(close_enough(s.volume, PI * 4.0 * path.length(), 0.02), "{} {}", s.volume, PI * 4.0 * path.length());
    let ring = [[30.0, 0.0, 0.0], [0.0, 30.0, 4.0], [-30.0, 0.0, 0.0], [0.0, -30.0, -4.0]];
    let m = sweep(&spline_path(&ring, true, &t).unwrap(), &rect(3.0, 2.0), &t, 1).unwrap();
    valid(&m, 1);
    // refusals
    assert!(spline_path(&pts[..1], false, &t).unwrap_err().message.contains("at least 2 points"));
    assert!(spline_path(&pts[..2], true, &t).unwrap_err().message.contains("at least 3"));
    assert!(spline_path(&[pts[0], pts[1], pts[1]], false, &t).unwrap_err().message.contains("points 2 and 3 are the same point"));
}

fn close_enough(got: f64, want: f64, rel: f64) -> bool {
    (got - want).abs() <= rel * want.abs()
}
