mod common;
use common::*;
use reopenscad_shapes::*;
use std::f64::consts::PI;

fn readme_outline() -> Outline {
    Outline::new(
        vec![
            OutlineItem::Point([0.0, 0.0]),
            OutlineItem::Corner { p: [80.0, 0.0], treat: Corner::Round(6.0) },
            OutlineItem::Corner { p: [80.0, 30.0], treat: Corner::Chamfer(2.0) },
            OutlineItem::Arc { through: [40.0, 42.0], to: [0.0, 30.0] },
        ],
        true,
    )
}

#[test]
fn readme_example() {
    let t = Tess::default();
    let o = readme_outline().resolve(&t).unwrap();
    assert!(o.closed);
    assert_eq!(o.anchors.len(), 4);
    // ranges are consecutive and cover everything
    let mut at = 0;
    for (i, a) in o.anchors.iter().enumerate() {
        assert_eq!((a.item, a.start), (i, at));
        assert!(a.end > a.start);
        at = a.end;
    }
    assert_eq!(at, o.points.len());
    assert_eq!(o.anchors[0].end - o.anchors[0].start, 1);
    assert_eq!(o.points[0], [0.0, 0.0]);
    assert_eq!(o.anchors[1].at, [80.0, 0.0]);
    // rounded corner: starts and ends on the two edges, 6 away from the corner
    let a = o.anchors[1];
    assert_eq!(o.points[a.start], [74.0, 0.0]);
    assert!((o.points[a.end - 1][0] - 80.0).abs() < 1e-12 && (o.points[a.end - 1][1] - 6.0).abs() < 1e-12);
    for p in &o.points[a.start..a.end] {
        assert!(((p[0] - 74.0).hypot(p[1] - 6.0) - 6.0).abs() < 1e-12);
    }
    // chamfer: two points; the second lies on the chord towards the arc's first facet
    let c = o.anchors[2];
    assert_eq!(c.end - c.start, 2);
    assert_eq!(o.points[c.start], [80.0, 28.0]);
    assert!((o.points[c.start + 1][0] - 80.0).hypot(o.points[c.start + 1][1] - 30.0) - 2.0 < 1e-12);
    // arc: every point on the circle through the three points, ends at `to`
    let r = o.anchors[3];
    assert_eq!(o.points[r.end - 1], [0.0, 30.0]);
    let (cx, cy) = (40.0, 42.0 - (40.0f64 * 40.0 + 144.0) / 24.0);
    let rad = 42.0 - cy;
    for p in &o.points[r.start..r.end] {
        assert!(((p[0] - cx).hypot(p[1] - cy) - rad).abs() < 1e-9, "{p:?}");
    }
    assert!(r.end - r.start >= 8);
    let s = o.to_shape().unwrap();
    s.validate().unwrap();
    // area: box 80 x 30, minus corner bits, plus the arc's cap (inscribed, so a bit less)
    let half = (40.0f64 / rad).asin();
    let cap = rad * rad * (half - half.sin() * half.cos());
    let want = 2400.0 - (36.0 - 9.0 * PI) + cap;
    assert!(s.area() < want && s.area() > want - 3.0, "{} vs {want}", s.area());
    let m = linear_extrude(&s, &LinearExtrudeParams::new(4.0), &t, 5).unwrap();
    valid(&m, 5);

    // finer tessellation changes point counts but not the anchors' corners
    let fine = readme_outline().resolve(&Tess::with_fe(0.001)).unwrap();
    assert!(fine.points.len() > o.points.len());
    for (a, b) in fine.anchors.iter().zip(&o.anchors) {
        assert_eq!(a.at, b.at);
    }
}

#[test]
fn open_paths_and_errors() {
    let t = Tess::default();
    let path = Outline::new(
        vec![
            OutlineItem::Point([0.0, 0.0]),
            OutlineItem::Corner { p: [10.0, 0.0], treat: Corner::Round(2.0) },
            OutlineItem::Point([10.0, 10.0]),
            OutlineItem::Spline(vec![[15.0, 12.0], [20.0, 10.0], [25.0, 15.0]]),
        ],
        false,
    );
    let r = path.resolve(&t).unwrap();
    assert!(!r.closed);
    assert_eq!(r.points[0], [0.0, 0.0]);
    assert_eq!(*r.points.last().unwrap(), [25.0, 15.0]);
    assert!(r.to_shape().is_err());
    // the spline passes through its points
    for q in [[15.0, 12.0], [20.0, 10.0]] {
        assert!(r.points.contains(&q));
    }
    // ends of an open path cannot be rounded; arcs need a start
    let bad = Outline::new(vec![OutlineItem::Corner { p: [0.0, 0.0], treat: Corner::Round(1.0) }, OutlineItem::Point([5.0, 0.0])], false);
    assert!(bad.resolve(&t).unwrap_err().message.contains("end of an open path"));
    let bad = Outline::new(vec![OutlineItem::Arc { through: [1.0, 1.0], to: [2.0, 0.0] }, OutlineItem::Point([5.0, 0.0])], false);
    assert!(bad.resolve(&t).unwrap_err().message.contains("cannot start with an arc"));
    // collinear arc, treatment that does not fit, repeated point
    let bad = Outline::new(vec![OutlineItem::Point([0.0, 0.0]), OutlineItem::Arc { through: [1.0, 0.0], to: [2.0, 0.0] }, OutlineItem::Point([1.0, 5.0])], true);
    assert!(bad.resolve(&t).unwrap_err().message.contains("one line"));
    let bad = Outline::new(
        vec![
            OutlineItem::Corner { p: [0.0, 0.0], treat: Corner::Round(3.0) },
            OutlineItem::Corner { p: [4.0, 0.0], treat: Corner::Round(3.0) },
            OutlineItem::Point([4.0, 4.0]),
            OutlineItem::Point([0.0, 4.0]),
        ],
        true,
    );
    assert!(bad.resolve(&t).unwrap_err().message.contains("does not fit"));
    let bad = Outline::from_points(&[[0.0, 0.0], [0.0, 0.0], [1.0, 1.0]]);
    assert!(bad.resolve(&t).unwrap_err().message.contains("repeats"));
    assert!(Outline::new(vec![], true).resolve(&t).is_err());

    // fully rounded: two r=5 corners on a 10 edge share their meeting point once
    let pill = Outline::new(
        vec![
            OutlineItem::Corner { p: [0.0, 0.0], treat: Corner::Round(5.0) },
            OutlineItem::Corner { p: [30.0, 0.0], treat: Corner::Round(5.0) },
            OutlineItem::Corner { p: [30.0, 10.0], treat: Corner::Round(5.0) },
            OutlineItem::Corner { p: [0.0, 10.0], treat: Corner::Round(5.0) },
        ],
        true,
    )
    .resolve(&t)
    .unwrap();
    let s = pill.to_shape().unwrap();
    let want = 200.0 + PI * 25.0;
    assert!(s.area() < want && s.area() > want - 0.5);
    for w in 0..pill.points.len() {
        assert_ne!(pill.points[w], pill.points[(w + 1) % pill.points.len()]);
    }
    assert_eq!(pill.anchors.last().unwrap().end, pill.points.len());
}

#[test]
fn splines() {
    // closed spline through the corners of a square: smooth, symmetric, bigger than the square
    let t = Tess::with_fe(0.001);
    let sq = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    let p = spline_points(&sq, true, &t).unwrap();
    let s = polygon(&p, None).unwrap();
    s.validate().unwrap();
    assert!(s.area() > 100.0 && s.area() < 100.0 * PI / 2.0 * 1.05);
    for q in sq {
        assert!(p.contains(&q));
    }
    // points on a circle: the spline stays near the circle
    let ring: Vec<[f64; 2]> = (0..12).map(|k| { let a = k as f64 * PI / 6.0; [20.0 * a.cos(), 20.0 * a.sin()] }).collect();
    let p = spline_points(&ring, true, &t).unwrap();
    for q in &p {
        assert!((q[0].hypot(q[1]) - 20.0).abs() < 0.05, "{q:?}");
    }
    // flattening follows fe: turn angle between chords is small everywhere, finer fe gives more points
    let coarse = spline_points(&ring, true, &Tess::with_fe(0.1)).unwrap();
    assert!(p.len() > 2 * coarse.len());
    // collinear points give a straight line with no extra points
    let line = spline_points(&[[0.0, 0.0], [1.0, 0.0], [3.0, 0.0]], false, &t).unwrap();
    assert_eq!(line, vec![[0.0, 0.0], [1.0, 0.0], [3.0, 0.0]]);
    assert!(spline_points(&[[0.0, 0.0]], false, &t).is_err());
    assert!(spline_points(&[[0.0, 0.0], [0.0, 0.0], [1.0, 0.0]], false, &t).is_err());
    // $fn: fixed number per span
    let f = spline_points(&sq, true, &Tess::with_fn(16)).unwrap();
    assert_eq!(f.len(), 16);
}

#[test]
fn tangent_and_intersect() {
    let a = Circle { c: [0.0, 0.0], r: 5.0 };
    let b = Circle { c: [20.0, 0.0], r: 5.0 };
    let t = tangents(a, b).unwrap();
    assert_eq!(t.outer, [[[0.0, 5.0], [20.0, 5.0]], [[0.0, -5.0], [20.0, -5.0]]]);
    let inner = t.inner.unwrap();
    // crossed belt: touch points are on the circles, the line is perpendicular to both radii
    for (k, l) in inner.iter().enumerate() {
        assert!((l[0][0].hypot(l[0][1]) - 5.0).abs() < 1e-12);
        assert!(((l[1][0] - 20.0).hypot(l[1][1]) - 5.0).abs() < 1e-12);
        let d = [l[1][0] - l[0][0], l[1][1] - l[0][1]];
        assert!((d[0] * l[0][0] + d[1] * l[0][1]).abs() < 1e-9);
        assert!((d[0] * (l[1][0] - 20.0) + d[1] * l[1][1]).abs() < 1e-9);
        assert!(if k == 0 { l[0][1] > 0.0 && l[1][1] < 0.0 } else { l[0][1] < 0.0 && l[1][1] > 0.0 });
    }
    // different radii, random placement: tangency holds
    let mut rng = Rng::new(5);
    for _ in 0..500 {
        let a = Circle { c: [rng.range(-10.0, 10.0), rng.range(-10.0, 10.0)], r: rng.range(0.0, 5.0) };
        let b = Circle { c: [rng.range(-10.0, 10.0), rng.range(-10.0, 10.0)], r: rng.range(0.0, 5.0) };
        let d = (a.c[0] - b.c[0]).hypot(a.c[1] - b.c[1]);
        match tangents(a, b) {
            Ok(t) => {
                assert!(d >= (a.r - b.r).abs());
                assert_eq!(t.inner.is_some(), a.r + b.r <= d);
                for l in t.outer.iter().chain(t.inner.iter().flatten()) {
                    let dir = [l[1][0] - l[0][0], l[1][1] - l[0][1]];
                    let len = dir[0].hypot(dir[1]).max(1e-300);
                    for (c, p) in [(a, l[0]), (b, l[1])] {
                        assert!(((p[0] - c.c[0]).hypot(p[1] - c.c[1]) - c.r).abs() < 1e-9);
                        assert!(((p[0] - c.c[0]) * dir[0] + (p[1] - c.c[1]) * dir[1]).abs() / len < 1e-7 * (1.0 + c.r));
                    }
                }
            }
            Err(_) => assert!(d < (a.r - b.r).abs() || d == 0.0),
        }
    }
    assert!(tangents(a, Circle { c: [1.0, 0.0], r: 1.0 }).is_err());
    assert!(tangents(a, Circle { c: [1.0, 0.0], r: -1.0 }).is_err());
    // overlapping circles: outer only
    assert!(tangents(a, Circle { c: [6.0, 0.0], r: 5.0 }).unwrap().inner.is_none());

    assert_eq!(intersect_lines([[0.0, 0.0], [1.0, 1.0]], [[0.0, 4.0], [1.0, 3.0]]).unwrap(), [2.0, 2.0]);
    assert_eq!(intersect_lines([[0.0, 0.0], [1.0, 0.0]], [[7.0, -3.0], [7.0, -2.0]]).unwrap(), [7.0, 0.0]);
    assert!(intersect_lines([[0.0, 0.0], [1.0, 1.0]], [[0.0, 1.0], [1.0, 2.0]]).unwrap_err().message.contains("parallel"));
    assert!(intersect_lines([[0.0, 0.0], [0.0, 0.0]], [[0.0, 1.0], [1.0, 2.0]]).is_err());
}
