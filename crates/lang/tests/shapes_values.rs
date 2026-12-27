//! Outlines, frames, components and helix: values that describe geometry without building it.

mod common;
use common::*;
use reopenscad_lang::*;

fn outline(expr: &str) -> std::sync::Arc<Outline> {
    match val(expr) {
        Value::Outline(o) => o,
        v => panic!("{expr} gave {}", v.describe()),
    }
}

fn frames(expr: &str) -> Vec<Frame> {
    let v = val(expr);
    match &v {
        Value::Frame(f) => vec![(**f).clone()],
        _ => v.elements().unwrap().iter().map(|f| f.as_frame().unwrap().clone()).collect(),
    }
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9)
}

#[test]
fn readme_outline() {
    let src = "side = outline([\n    [0, 0],\n    corner([80, 0], r=6),\n    corner([80, 30], chamfer=2),\n    arc(through=[40, 42], to=[0, 30])\n]);\nlinear_extrude(4) polygon(side);";
    let s = ev(src);
    let n = &s.parts[0].node;
    assert_eq!((n.op, n.children[0].op), ("linear_extrude", "polygon"));
    let o = match n.children[0].args.get("points") {
        Some(Value::Outline(o)) => o.clone(),
        v => panic!("polygon keeps the outline, got {v:?}"),
    };
    assert!(o.closed);
    assert_eq!(o.items.len(), 4, "four corners, whatever the point count");
    assert_eq!(o.points[0], [0.0, 0.0]);
    // the rounded corner starts 6 before the corner and ends 6 after it
    let r = &o.items[1];
    assert_eq!(r.at, [80.0, 0.0]);
    let first = o.points[r.start as usize];
    let last = o.points[(r.start + r.count - 1) as usize];
    assert!((first[0] - 74.0).abs() < 1e-9 && first[1].abs() < 1e-9, "{first:?}");
    assert!((last[0] - 80.0).abs() < 1e-9 && (last[1] - 6.0).abs() < 1e-9, "{last:?}");
    assert!(r.count > 4, "resolved at $fe");
    // every point of the fillet is 6 from its centre
    for p in &o.points[r.start as usize..(r.start + r.count) as usize] {
        assert!((((p[0] - 74.0).powi(2) + (p[1] - 6.0).powi(2)).sqrt() - 6.0).abs() < 1e-9);
    }
    // the chamfer is two points
    let c = &o.items[2];
    assert_eq!(c.count, 2);
    assert!((o.points[c.start as usize][1] - 28.0).abs() < 1e-9);
    let after = o.points[c.start as usize + 1];
    assert!((((after[0] - 80.0).powi(2) + (after[1] - 30.0).powi(2)).sqrt() - 2.0).abs() < 0.05, "{after:?}");
    // the arc passes through its middle point and ends on its end point
    let a = &o.items[3];
    let pts = &o.points[a.start as usize..(a.start + a.count) as usize];
    assert_eq!(*pts.last().unwrap(), [0.0, 30.0]);
    assert!(pts.iter().any(|p| (p[0] - 40.0).abs() < 1.5 && (p[1] - 42.0).abs() < 0.05), "{pts:?}");
    assert!(pts.iter().all(|p| p[1] >= 30.0 - 1e-9 && p[1] <= 42.0 + 1e-9));
}

#[test]
fn outlines_follow_fe_and_fn() {
    let coarse = outline("let ($fe = 0.5) outline([[0, 0], corner([10, 0], r = 3), [10, 10], [0, 10]])");
    let fine = outline("let ($fe = 0.001) outline([[0, 0], corner([10, 0], r = 3), [10, 10], [0, 10]])");
    assert!(fine.points.len() > coarse.points.len() * 3);
    assert_eq!(fine.items.len(), coarse.items.len(), "corner correspondence survives the resolution");
    let exact = outline("let ($fn = 8) outline([[0, 0], corner([10, 0], r = 3), [10, 10], [0, 10]])");
    assert_eq!(exact.items[1].count, 3, "a quarter of 8 segments is 2 segments, 3 points");
    // the worst gap between chord and true arc stays below $fe
    let o = outline("let ($fe = 0.01) outline([[0, 0], corner([10, 0], r = 3), [10, 10], [0, 10]])");
    let it = &o.items[1];
    let p = &o.points[it.start as usize..(it.start + it.count) as usize];
    for w in p.windows(2) {
        let mid = [(w[0][0] + w[1][0]) / 2.0, (w[0][1] + w[1][1]) / 2.0];
        let sag = 3.0 - ((mid[0] - 7.0).powi(2) + (mid[1] - 3.0).powi(2)).sqrt();
        assert!(sag <= 0.01 + 1e-9 && sag >= 0.0, "sag {sag}");
    }
}

#[test]
fn outline_values_behave_like_point_lists() {
    assert_eq!(num("len(outline([[0, 0], [4, 0], [4, 3]]))"), 3.0);
    assert_eq!(text("outline([[0, 0], [4, 0], [4, 3]])[1]"), "[4, 0]");
    assert_eq!(text("[for (p = outline([[0, 0], [4, 0], [4, 3]])) p.x]"), "[0, 4, 4]");
    assert!(!outline("outline([[0, 0], [4, 0], [4, 3]], closed = false)").closed);
    // open paths work for sweep, closed ones for polygon, band and loft
    ev("sweep(outline([[0, 0], corner([20, 0], r = 5), [20, 20]], closed = false)) circle(1);");
    ev("o = outline([[0, 0], corner([20, 0], r = 5), [20, 20]]);\nlinear_extrude(1) band(o, -1, 1);\nloft([[0, o], [5, o]]);");
    expect_err("polygon(outline([[0, 0], [4, 0], [4, 3]], closed = false));", ErrorKind::Type, 1, &["polygon", "closed"]);
}

#[test]
fn outline_errors() {
    expect_err("o = outline([[0, 0], [1, 0]]);", ErrorKind::Type, 1, &["at least 3"]);
    expect_err("o = outline([[0, 0], corner([10, 0], r = 20), [10, 10]]);", ErrorKind::Type, 1, &["the radius 20 at [10, 0] does not fit", "only 10 mm long"]);
    expect_err("o = outline([[0, 0], corner([10, 0], r = 1, chamfer = 1), [10, 10]]);", ErrorKind::Type, 1, &["corner: takes `r=` or `chamfer=`, not both"]);
    expect_err("o = outline([[0, 0], [1, 0], 5]);", ErrorKind::Type, 1, &["outline", "item 2"]);
    expect_err("o = outline([arc(through = [1, 1], to = [2, 0]), [1, 0], [0, 0]]);", ErrorKind::Type, 1, &["arc", "start"]);
    expect_err("o = outline([[0, 0], arc(through = [1, 0], to = [2, 0]), [1, 5]]);", ErrorKind::Type, 1, &["straight line"]);
    expect_err("o = outline([[0, 0], [5, 0], [5, 5]], closd = true);", ErrorKind::UnknownName, 1, &["did you mean `closed`?"]);
    // loft matches corner to corner: outlines with different corner counts do not join
    expect_err(
        "a = outline([[0, 0], corner([9, 0], r = 2), [9, 9], [0, 9]]);\nb = outline([[0, 0], [9, 0], [4, 9]]);\nloft([[0, a], [5, b]]);",
        ErrorKind::Type,
        3,
        &["loft", "4 corners", "3"],
    );
    // equal corner counts join even when the point counts differ
    ev("a = outline([[0, 0], corner([9, 0], r = 2), [9, 9], [0, 9]]);\nb = outline([[0, 0], [9, 0], [9, 9], [0, 9]]);\nloft([[0, a], [5, b]]);");
}

#[test]
fn tangent_intersect_spline() {
    // two equal circles side by side: the outer tangents are horizontal
    let t = val("tangent([[0, 0], 5], [[20, 0], 5])");
    let lines = t.elements().unwrap();
    assert_eq!(lines.len(), 2);
    let l0: Vec<Vec<f64>> = match &lines[0] {
        Value::Mat(m) => m.iter_rows().map(|r| r.to_vec()).collect(),
        v => panic!("{v:?}"),
    };
    assert!(l0.iter().all(|p| (p[1].abs() - 5.0).abs() < 1e-9), "{l0:?}");
    assert!((l0[0][0]).abs() < 1e-9 && (l0[1][0] - 20.0).abs() < 1e-9);
    assert_eq!(val("tangent([[0, 0], 5], [[20, 0], 5], inner = true)").elements().unwrap().len(), 2);
    expect_err("t = tangent([[0, 0], 5], [[1, 0], 2]);", ErrorKind::Type, 1, &["inside"]);

    assert_eq!(text("intersect([[0, 0], [10, 10]], [[0, 10], [10, 0]])"), "[5, 5]");
    assert_eq!(text("intersect([[0, 0], [1, 0]], [[5, -1], [5, 1]])"), "[5, 0]");
    expect_err("p = intersect([[0, 0], [1, 0]], [[0, 1], [1, 1]]);", ErrorKind::Type, 1, &["parallel"]);

    let sp = outline("spline([[0, 0], [10, 5], [20, 0]])");
    assert!(!sp.closed);
    assert!(sp.points.len() > 10);
    assert_eq!(sp.points[0], [0.0, 0.0]);
    assert_eq!(*sp.points.last().unwrap(), [20.0, 0.0]);
    assert!(sp.points.iter().any(|p| (p[0] - 10.0).abs() < 1e-9 && (p[1] - 5.0).abs() < 1e-9), "passes through its points");
    assert!(outline("spline([[0, 0], [10, 5], [20, 0], [10, -5]], closed = true)").closed);
    // 3D points give a 3D path
    assert!(matches!(val("spline([[0, 0, 0], [10, 5, 2], [20, 0, 4]])"), Value::Mat(m) if m.cols == 3 && m.rows() > 10));
    expect_err("s = spline([[0, 0]]);", ErrorKind::Type, 1, &["spline"]);
}

#[test]
fn frames_basics() {
    let f = &frames("frame([1, 2, 3])")[0];
    assert_eq!((f.origin, f.x, f.y, f.z), ([1.0, 2.0, 3.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]));
    // rotate like rotate([x, y, z]): 90 about Y sends Z to X
    let f = &frames("frame([0, 0, 5], [0, 90, 0])")[0];
    assert!(close(f.z, [1.0, 0.0, 0.0]) && close(f.x, [0.0, 0.0, -1.0]));
    assert_eq!(text("frame([1, 2, 3]).origin"), "[1, 2, 3]");
    assert_eq!(text("frame([1, 2, 3], [0, 0, 90]).x"), "[0, 1, 0]");
    // apply converts a point from the frame to the world
    assert_eq!(text("apply(frame([10, 0, 0], [0, 0, 90]), [1, 0, 0])"), "[10, 1, 0]");
    assert_eq!(text("apply(frame([10, 0, 0]), [[1, 0, 0], [0, 2, 0]])"), "[[11, 0, 0], [10, 2, 0]]");
    assert_eq!(text("apply(frame([10, 5, 0]), [1, 1])"), "[11, 6, 0]");
    expect_err("f = frame(5);", ErrorKind::Type, 1, &["frame: `origin`"]);
    expect_err("x = frame([0, 0, 0]).w;", ErrorKind::UnknownName, 1, &["frame", "origin"]);
}

#[test]
fn frame_lists() {
    // grid: count and overall size, centred
    let g = frames("grid([2, 2], [70, 40])");
    let o: Vec<[f64; 3]> = g.iter().map(|f| f.origin).collect();
    assert_eq!(o, vec![[-35.0, -20.0, 0.0], [35.0, -20.0, 0.0], [-35.0, 20.0, 0.0], [35.0, 20.0, 0.0]]);
    assert_eq!(frames("grid([3, 1], [20, 0])").iter().map(|f| f.origin[0]).collect::<Vec<_>>(), vec![-10.0, 0.0, 10.0]);
    assert_eq!(frames("grid([3, 2], spacing = [5, 8])").len(), 6);
    assert_eq!(frames("grid([1, 1], [70, 40])")[0].origin, [0.0, 0.0, 0.0]);
    expect_err("g = grid([2, 0], [1, 1]);", ErrorKind::Type, 1, &["grid"]);

    // around: n frames on a circle, X pointing outward
    let a = frames("around(4, d = 20)");
    assert_eq!(a.len(), 4);
    assert!(close(a[0].origin, [10.0, 0.0, 0.0]) && close(a[0].x, [1.0, 0.0, 0.0]));
    assert!(close(a[1].origin, [0.0, 10.0, 0.0]) && close(a[1].x, [0.0, 1.0, 0.0]));
    assert!(close(a[2].origin, [-10.0, 0.0, 0.0]));
    assert!(a.iter().all(|f| close(f.z, [0.0, 0.0, 1.0])));

    // along: n frames spread over a path, X following it
    let l = frames("along([[0, 0], [10, 0], [10, 10]], 5)");
    assert_eq!(l.len(), 5);
    assert!(close(l[0].origin, [0.0, 0.0, 0.0]) && close(l[0].x, [1.0, 0.0, 0.0]));
    assert!(close(l[1].origin, [5.0, 0.0, 0.0]));
    assert!(close(l[3].origin, [10.0, 5.0, 0.0]) && close(l[3].x, [0.0, 1.0, 0.0]));
    assert!(close(l[4].origin, [10.0, 10.0, 0.0]));
    expect_err("l = along([[0, 0]], 3);", ErrorKind::Type, 1, &["along"]);
}

#[test]
fn place_and_attach() {
    let n = node("corners = grid([2, 2], [70, 40]);\nplace(corners) cylinder(h = 6, d = 5);");
    assert_eq!(n.op, "place");
    let ms = n.matrices();
    assert_eq!(ms.len(), 4);
    assert_eq!((ms[3][0][3], ms[3][1][3]), (35.0, 20.0));
    assert_eq!(node("place(frame([1, 2, 3])) cube(1);").matrix().unwrap()[2][3], 3.0);
    // nothing to place it at: nothing is built
    assert!(ev("place([]) cube(1);").parts.is_empty());
    // attach(a, to=b): frame `a` of the child lands on frame `b`
    let n = node("attach(frame([0, 0, 2]), to = frame([10, 0, 0])) cube(1);");
    let m = n.matrix().unwrap();
    assert_eq!((m[0][3], m[1][3], m[2][3]), (10.0, 0.0, -2.0));
    let n = node("attach(frame([0, 0, 0], [0, 0, 90]), to = frame([0, 0, 0])) cube(1);");
    let m = n.matrix().unwrap();
    assert!((m[0][1] - 1.0).abs() < 1e-12 && (m[1][0] + 1.0).abs() < 1e-12, "the child is turned back by 90: {m:?}");
    expect_err("place(5) cube(1);", ErrorKind::Type, 1, &["place: `f` must be a frame or a list of frames"]);
    expect_err("attach(frame([0, 0, 0])) cube(1);", ErrorKind::Arguments, 1, &["attach() needs `to`"]);
}

#[test]
fn components() {
    let src = "component hinge(width, d = 5) {\n    axis = frame([0, 0, d], [0, 90, 0]);\n    pin_d = d - 0.4;\n    function clearance() = pin_d + 0.2;\n    module leaf() { cube([width, d, 1]); }\n    module pin()  { cylinder(h = width, d = pin_d); }\n}\n\nh = hinge(40);\nrim = frame([0, 20, 30]);\npart(\"Leaf\") place(rim) h.leaf();\npart(\"Pin\") h.pin();\necho(h.pin_d, h.width, h.d);\necho(h.clearance());\nstate(\"open\") move(\"Leaf\", around = h.axis, angle = 110);";
    let s = ev(src);
    assert_eq!(s.echoes[0].text, "4.6, 40, 5");
    assert_eq!(s.echoes[1].text, "4.8");
    let leaf = &s.part("Leaf").unwrap().node;
    assert_eq!((leaf.op, leaf.children[0].op), ("place", "cube"));
    assert_eq!(leaf.children[0].args.vec3("size"), Some([40.0, 5.0, 1.0]));
    assert_eq!(s.source(leaf.children[0].src).line, 5);
    assert_eq!(s.part("Pin").unwrap().node.args.num("r1"), Some(2.3));
    assert!(matches!(&s.states[0].ops[0], StateOp::Move { around: Some(f), .. } if f.origin == [0.0, 0.0, 5.0]));
    assert!(s.definitions.iter().any(|d| d.name == "hinge" && d.kind == DefKind::Component && d.params == vec!["width", "d"]));
    assert!(matches!(s.global("h"), Some(Value::Record(_))));

    // two instances are independent
    let s = ev(&src.replace("echo(h.clearance());", "h2 = hinge(10, d = 8);\necho(h2.pin_d, h.pin_d);"));
    assert_eq!(s.echoes[1].text, "7.6, 4.6");

    let with = |tail: &str| format!("component c(a) {{ b = a * 2; module m(k = 1) cube(b * k); }}\nx = c(1);\n{tail}");
    expect_err(&with("echo(x.bb);"), ErrorKind::UnknownName, 3, &["no field `bb`", "did you mean `b`?"]);
    expect_err(&with("x.mm();"), ErrorKind::UnknownName, 3, &["`mm`", "did you mean `m`?"]);
    expect_err(&with("x.b();"), ErrorKind::Type, 3, &["`x.b` is number 2, not a module"]);
    expect_err(&with("y = x.m;\ncube(y);"), ErrorKind::Type, 4, &["cube"]);
    expect_err(&with("x.m(q = 2);"), ErrorKind::UnknownName, 3, &["no parameter `q`"]);
    expect_err(&with("z = c();"), ErrorKind::Arguments, 3, &["`c` needs argument `a`"]);
    expect_err(&with("c(1);"), ErrorKind::Type, 3, &["component"]);
    // a component builds nothing by itself
    expect_err("component c() { cube(1); }\nx = c();", ErrorKind::Scene, 1, &["component"]);
    // module arguments and children work through the record
    let n = node(&with("x.m(k = 3);"));
    assert_eq!(n.args.vec3("size"), Some([6.0, 6.0, 6.0]));
    let n = node("component c() { module wrap() translate([1, 0, 0]) children(); }\nk = c();\nk.wrap() sphere(1);");
    assert_eq!((n.op, n.children[0].op), ("translate", "sphere"));
}

#[test]
fn helix_is_a_path() {
    let h = val("helix(d = 10, pitch = 2, turns = 3)");
    let (rows, first, last) = match &h {
        Value::Mat(m) => (m.rows(), m.row(0).to_vec(), m.row(m.rows() - 1).to_vec()),
        v => panic!("{v:?}"),
    };
    assert!(rows > 30);
    assert!(close([first[0], first[1], first[2]], [5.0, 0.0, 0.0]));
    assert!(close([last[0], last[1], last[2]], [5.0, 0.0, 6.0]));
    let coarse = val("helix(d = 10, pitch = 2, turns = 3, $fn = 8)");
    assert_eq!(coarse.len(), Some(25));
    ev("sweep(helix(d = 10, pitch = 2, turns = 3)) circle(0.5);");
    expect_err("h = helix(d = 0, pitch = 2, turns = 3);", ErrorKind::Type, 1, &["helix"]);
}
