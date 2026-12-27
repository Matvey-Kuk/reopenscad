//! The geometry IR: one node per primitive, transform, boolean and extrude, with checked arguments.

mod common;
use common::*;
use reopenscad_lang::*;

#[test]
fn primitives_have_evaluated_arguments_and_a_source_line() {
    let s = ev("w = 4;\n\ncube([w, w * 2, 1], center = true);");
    let n = &s.parts[0].node;
    assert_eq!(n.op, "cube");
    assert_eq!(n.args.vec3("size"), Some([4.0, 8.0, 1.0]));
    assert!(n.args.bool("center"));
    assert_eq!(n.dim, Dim::D3);
    assert_eq!(n.fe, 0.02);
    assert_eq!(n.fn_, 0);
    assert_eq!(s.source_location(n.src), "t.reopenscad:3");
    assert_eq!(s.source(0).line, 0, "0 is the unknown source");
    assert!(s.parts[0].implicit && s.parts[0].name == "t");
}

#[test]
fn circle_sphere_and_cylinder_are_normalised() {
    assert_eq!(node("circle(d = 10);").args.num("r"), Some(5.0));
    assert_eq!(node("circle(3);").args.num("r"), Some(3.0));
    assert_eq!(node("sphere(d = 4);").args.num("r"), Some(2.0));
    let c = node("cylinder(h = 10, d = 6);");
    assert_eq!((c.args.num("h"), c.args.num("r1"), c.args.num("r2")), (Some(10.0), Some(3.0), Some(3.0)));
    let c = node("cylinder(h = 10, d1 = 6, d2 = 2, center = true);");
    assert_eq!((c.args.num("r1"), c.args.num("r2"), c.args.bool("center")), (Some(3.0), Some(1.0), true));
    // OpenSCAD habit: `r` alone is the radius
    let c = node("cylinder(h = 10, r = 4);");
    assert_eq!((c.args.num("r1"), c.args.num("round").unwrap_or(0.0)), (Some(4.0), 0.0));
    // README form: with a diameter, `r` rounds the rims
    let c = node("cylinder(h = 10, d = 8, r = 1);");
    assert_eq!((c.args.num("r1"), c.args.num("round")), (Some(4.0), Some(1.0)));
    let c = node("cylinder(from = [0, 0, 0], to = [10, 0, 0], d = 2);");
    assert_eq!(c.args.vec3("to"), Some([10.0, 0.0, 0.0]));
    expect_err("cylinder(h = 10);", ErrorKind::Arguments, 1, &["cylinder", "d"]);
    expect_err("cylinder(h = 10, d = 4, d1 = 2);", ErrorKind::Arguments, 1, &["cylinder"]);
    expect_err("cylinder(from = [0, 0, 0], d = 2);", ErrorKind::Arguments, 1, &["both `from=` and `to=`"]);
    expect_err("cylinder(h = 2, d = 4, r = 1.5);", ErrorKind::Type, 1, &["cylinder"]);
}

#[test]
fn every_readme_shape_and_operation_is_known() {
    let src = r#"
        o = outline([[0, 0], corner([80, 0], r = 6), corner([80, 30], chamfer = 2), arc(through = [40, 42], to = [0, 30])]);
        linear_extrude(1) { square([4, 2], r = 0.5); translate([9, 0]) circle(d = 3); translate([18, 0]) ellipse([4, 2]); }
        linear_extrude(1) { sector(d = 10, angle = 90); ngon(6, d = 5); slot([0, 0], [10, 0], d = 4); band(o, 0, 2); polygon(o); text("Hi", size = 5); }
        linear_extrude(1) offset(1) square(3);
        linear_extrude(1) projection() cube(3);
        cube(3, r = 0.5); cube([1, 2, 3], chamfer = 0.2); sphere(d = 3); torus(d = 10, tube = 2);
        cylinder(h = 3, d = 2, chamfer = 0.2); tube(h = 5, d = 10, wall = 1);
        capsule([0, 0, 0], [0, 0, 9], d = 3); wedge([3, 4, 5]);
        thread(d = 3, pitch = 0.5, h = 10, fit = 0.1); thread(d = 3, pitch = 0.5, h = 10, internal = true);
        pipe([[0, 0, 0], [10, 0, 0], [10, 10, 0]], d = 3, wall = 0.5, bend = 4);
        patch([[[0, 0, 0], [5, 0, 1]], [[0, 5, 1], [5, 5, 0]]], 1);
        difference() { cube(5); half(frame([0, 0, 2])); }
        polyhedron([[0,0,0],[1,0,0],[0,1,0],[0,0,1]], [[0,2,1],[0,1,3],[1,2,3],[0,3,2]]);
        linear_extrude(4, chamfer = [0.5, 1]) polygon(o);
        linear_extrude(4, fillet = 0.5) square(3);
        rotate_extrude(180) translate([5, 0]) circle(1);
        loft([[0, o], [10, o]], smooth = true);
        sweep(helix(d = 10, pitch = 2, turns = 3)) circle(0.5);
        wrap(d = 20) linear_extrude(1) text("label");
        union() { cube(1); sphere(1); }
        intersection() { cube(2); sphere(1.2); }
        hull() { cube(1); translate([5, 0, 0]) sphere(1); }
        minkowski() { cube(1); sphere(0.2); }
        translate([1, 2, 3]) rotate([0, 90, 0]) scale([1, 2, 1]) multmatrix([[1,0,0,1],[0,1,0,0],[0,0,1,0],[0,0,0,1]]) mirror([1, 0, 0], copy = true) cube(1);
        shell(1.2, open = "top") linear_extrude(10) square(20);
        color("red") cube(1);
        place(grid([2, 2], [70, 40])) cylinder(h = 6, d = 5);
        attach(frame([0, 0, 1]), to = frame([10, 0, 0], [0, 90, 0])) cube(1);
        import("bracket.stl");
    "#;
    let s = ev(src);
    let counts: std::collections::HashMap<_, _> = s.node_counts().into_iter().collect();
    for op in [
        "square", "circle", "ellipse", "sector", "ngon", "slot", "band", "polygon", "text", "offset", "projection", "cube", "sphere", "torus",
        "cylinder", "tube", "capsule", "wedge", "thread", "pipe", "patch", "half", "polyhedron", "linear_extrude", "rotate_extrude", "loft",
        "sweep", "wrap", "union", "difference", "intersection", "hull", "minkowski", "translate", "rotate", "scale", "multmatrix", "mirror",
        "shell", "color", "place", "attach", "import",
    ] {
        assert!(counts.contains_key(op), "missing node for {op} in {counts:?}");
    }
}

#[test]
fn one_node_per_child_statement() {
    // a loop is one child (implicit union), so difference() subtracts from the whole loop
    let n = node("difference() {\n  for (i = [0:2]) translate([i * 5, 0, 0]) cube(4);\n  sphere(1);\n}");
    assert_eq!(n.op, "difference");
    assert_eq!(n.children.len(), 2);
    assert_eq!(n.children[0].op, "group");
    assert_eq!(n.children[0].children.len(), 3);
    assert_eq!(n.children[1].op, "sphere");
    // an `if` that builds nothing as the first child of difference(): nothing is left
    let s = ev("difference() { if (false) cube(1); sphere(1); }\ncube(2);");
    assert_eq!(s.parts[0].node.op, "cube");
    // a module call that builds several shapes is one child
    let n = node("module pair() { cube(1); sphere(1); }\nintersection() { pair(); cube(5); }");
    assert_eq!(n.children.len(), 2);
    assert_eq!(n.children[0].op, "group");
    // transforms with several children hold them all
    let n = node("translate([1, 0, 0]) { cube(1); sphere(1); }");
    assert_eq!(n.children.len(), 2);
    // echo, assert and assignments are not children
    let n = node("union() { a = 2; echo(a); assert(a > 1); cube(a); }");
    assert_eq!(n.children.len(), 1);
}

#[test]
fn children_and_module_arguments() {
    let src = "module ring(n, r) { for (i = [0 : n - 1]) rotate([0, 0, i * 360 / n]) translate([r, 0, 0]) children(); }\nring(4, 10) cube(1);";
    let n = node(src);
    assert_eq!(n.op, "group");
    assert_eq!(n.children.len(), 4);
    assert_eq!(n.children[1].args.vec3("a"), Some([0.0, 0.0, 90.0]));
    assert_eq!(n.children[1].children[0].children[0].op, "cube");
    // the cube's source is the line where it is written, not the module's
    let s = ev(src);
    let mut lines = vec![];
    s.parts[0].node.walk(&mut |n| {
        if n.op == "cube" {
            lines.push(s.source(n.src).line)
        }
    });
    assert_eq!(lines, vec![2, 2, 2, 2]);

    assert_eq!(echoes("module m() { echo($children); children(1); }\nm() { cube(1); sphere(1); cylinder(h = 1, d = 1); }"), vec!["3"]);
    let n = node("module m() { children(1); }\nm() { cube(1); sphere(1); }");
    assert_eq!(n.op, "sphere");
    let n = node("module m() { children([0, 1]); }\nm() { cube(1); sphere(1); cylinder(h = 1, d = 1); }");
    assert_eq!(n.children.len(), 2);
    // children see the caller's variables, not the module's
    let n = node("module m() { w = 9; children(); }\nw = 2;\nm() cube(w);");
    assert_eq!(n.args.vec3("size"), Some([2.0, 2.0, 2.0]));
    // nested modules pass children through
    let n = node("module inner() { translate([1, 0, 0]) children(); }\nmodule outer() { inner() children(); }\nouter() sphere(1);");
    assert_eq!((n.op, n.children[0].op), ("translate", "sphere"));
}

#[test]
fn control_flow() {
    let n = node("x = 3;\nif (x > 2) cube(1); else sphere(1);");
    assert_eq!(n.op, "cube");
    let n = node("x = 1;\nif (x > 2) cube(1); else if (x > 0) sphere(1); else cylinder(h = 1, d = 1);");
    assert_eq!(n.op, "sphere");
    let s = ev("for (i = [0:1], j = [0:2]) translate([i, j, 0]) cube(0.5);");
    assert_eq!(s.parts[0].node.children.len(), 6);
    let s = ev("for (p = [[1, 2], [3, 4]]) translate(p) cube(0.5);");
    assert_eq!(s.parts[0].node.children[1].args.vec3("v"), Some([3.0, 4.0, 0.0]));
    let n = node("let (a = 2, b = a * 2) cube([a, b, 1]);");
    assert_eq!(n.args.vec3("size"), Some([2.0, 4.0, 1.0]));
}

#[test]
fn fe_and_fn_reach_the_nodes() {
    let s = ev("$fe = 0.1;\nsphere(5);\nsphere(5, $fn = 32);\nmodule m() cylinder(h = 1, d = 2);\nm($fn = 6);\ntranslate([9, 0, 0]) { $fe = 0.5; sphere(1); }");
    let k = &s.parts[0].node.children;
    assert_eq!((k[0].fe, k[0].fn_), (0.1, 0));
    assert_eq!(k[1].fn_, 32);
    assert_eq!(k[2].fn_, 6);
    assert_eq!(k[3].children[0].fe, 0.5);
    assert_eq!(echoes("echo($fe, $fn);"), vec!["0.02, 0"]);
}

#[test]
fn modifiers() {
    let s = ev("cube(1);\n*sphere(1);\n#cylinder(h = 1, d = 1);\n%translate([5, 0, 0]) cube(2);");
    let k = &s.parts[0].node.children;
    assert_eq!(k.len(), 2, "`*` disables, `%` is background only");
    assert!(k[1].highlight);
    assert_eq!(s.background.len(), 1);
    assert_eq!(s.background[0].op, "translate");
}

#[test]
fn two_d_and_three_d_do_not_mix() {
    expect_err("union() {\n  cube(1);\n  square(1);\n}", ErrorKind::Geometry, 1, &["2D", "3D"]);
    expect_err("cube(1);\ncircle(1);", ErrorKind::Geometry, 2, &["2D", "3D"]);
    expect_err("linear_extrude(2) cube(1);", ErrorKind::Geometry, 1, &["linear_extrude", "2D"]);
    expect_err("offset(1) cube(1);", ErrorKind::Geometry, 1, &["2D"]);
    expect_err("projection() square(1);", ErrorKind::Geometry, 1, &["3D"]);
    expect_err("rotate([90, 0, 0]) square(1);", ErrorKind::Geometry, 1, &["2D", "only turn about Z"]);
    expect_err("translate([0, 0, 1]) square(1);", ErrorKind::Geometry, 1, &["2D", "Z"]);
    assert_eq!(node("rotate(45) square(1);").dim, Dim::D2);
    assert_eq!(node("translate([1, 2]) square(1);").dim, Dim::D2);
    assert_eq!(node("linear_extrude(2) square(1);").dim, Dim::D3);
    assert_eq!(node("projection() cube(1);").dim, Dim::D2);
}

#[test]
fn half_and_shell_rules() {
    ev("difference() { cube(5); half(frame([0, 0, 2])); }");
    ev("intersection() { cube(5); translate([0, 0, 1]) half(frame([0, 0, 2])); }");
    expect_err("half(frame([0, 0, 2]));", ErrorKind::Geometry, 1, &["half"]);
    expect_err("union() { cube(1); half(frame([0, 0, 0])); }", ErrorKind::Geometry, 1, &["half"]);
    expect_err("difference() { half(frame([0, 0, 0])); cube(1); }", ErrorKind::Geometry, 1, &["half"]);
    ev("shell(1) linear_extrude(5) square(10);");
    ev("shell(1) translate([1, 0, 0]) rotate(30) linear_extrude(5) square(10);");
    expect_err("shell(1) rotate_extrude() translate([5, 0]) square(2);", ErrorKind::Geometry, 1, &["`rotate_extrude`", "hollowing it isn\u{27}t reliable"]);
    expect_err("shell(1) { linear_extrude(5) square(10); linear_extrude(5) circle(2); }", ErrorKind::Geometry, 1, &["shell() hollows one"]);
    ev("shell(1, open = \"none\") loft([[0, [[0,0],[5,0],[5,5],[0,5]]], [9, [[1,1],[4,1],[4,4],[1,4]]]]);");
    expect_err("shell(1) cube(10);", ErrorKind::Geometry, 1, &["shell() hollows one linear_extrude() or loft()", "`cube`", "hollowing it isn\u{27}t reliable"]);
    expect_err("shell(1, open = \"left\") linear_extrude(5) square(10);", ErrorKind::Type, 1, &["`open` must be one of"]);
}

#[test]
fn loft_sections_are_checked() {
    let n = node("a = [[0,0],[4,0],[4,4],[0,4]];\nloft([[0, a], [5, a], [frame([0, 0, 9], [10, 0, 0]), a]]);");
    assert_eq!(n.op, "loft");
    expect_err("loft([[0, [[0,0],[4,0],[4,4],[0,4]]], [5, [[0,0],[4,0],[2,4]]]]);", ErrorKind::Type, 1, &["equal counts", "section 0 has 4 points and section 1 has 3"]);
    expect_err("loft([[0, [[0,0],[4,0],[4,4]]]]);", ErrorKind::Type, 1, &["at least 2 sections"]);
    expect_err("loft([[0, 5], [1, 6]]);", ErrorKind::Type, 1, &["section 0"]);
}

#[test]
fn transforms_expose_matrices() {
    let n = node("translate([1, 2, 3]) cube(1);");
    let m = n.matrix().unwrap();
    assert_eq!((m[0][3], m[1][3], m[2][3]), (1.0, 2.0, 3.0));
    let n = node("rotate([0, 0, 90]) cube(1);");
    let m = n.matrix().unwrap();
    assert_eq!((m[0][0], m[0][1], m[1][0], m[1][1]), (0.0, -1.0, 1.0, 0.0));
    let n = node("rotate(90, [0, 0, 1]) cube(1);");
    assert_eq!(n.matrix().unwrap()[1][0], 1.0);
    let n = node("scale(2) cube(1);");
    assert_eq!(n.matrix().unwrap()[2][2], 2.0);
    let n = node("mirror([1, 0, 0]) cube(1);");
    assert_eq!(n.matrix().unwrap()[0][0], -1.0);
    let n = node("mirror([1, 0, 0], copy = true) cube(1);");
    assert_eq!(n.matrices().len(), 2);
    let n = node("place(grid([2, 3], [10, 20])) cube(1);");
    assert_eq!(n.matrices().len(), 6);
    assert!(node("cube(1);").matrix().is_none());
    expect_err("scale([1, 0, 1]) cube(1);", ErrorKind::Type, 1, &["scale"]);
    expect_err("mirror([0, 0, 0]) cube(1);", ErrorKind::Type, 1, &["mirror"]);
    expect_err("multmatrix([[1, 0], [0, 1]]) cube(1);", ErrorKind::Type, 1, &["multmatrix"]);
}

#[test]
fn fingerprints_ignore_or_include_the_source() {
    let a = node("cube([1, 2, 3]);");
    let b = node("echo(1);\ncube([1, 2, 3]);");
    let c = node("cube([1, 2, 4]);");
    assert_eq!(a.fingerprint(false), b.fingerprint(false));
    assert_ne!(a.fingerprint(true), b.fingerprint(true));
    assert_ne!(a.fingerprint(false), c.fingerprint(false));
    assert_ne!(node("sphere(1);").fingerprint(false), node("sphere(1, $fn = 8);").fingerprint(false));
    assert_ne!(node("union() { cube(1); sphere(1); }").fingerprint(false), node("union() { sphere(1); cube(1); }").fingerprint(false));
}

#[test]
fn colours() {
    let n = node("color(\"steelblue\") cube(1);");
    let c = n.args.nums("c").unwrap();
    assert!(approx(c[0], 70.0 / 255.0) && approx(c[2], 180.0 / 255.0) && c[3] == 1.0);
    assert_eq!(node("color(\"#ff000080\") cube(1);").args.nums("c").unwrap()[0], 1.0);
    assert_eq!(node("color([0.1, 0.2, 0.3], 0.5) cube(1);").args.nums("c").unwrap(), &[0.1, 0.2, 0.3, 0.5]);
}

#[test]
fn import_and_scans() {
    let n = node("import(\"bracket.stl\");");
    assert_eq!((n.dim, n.args.str("file")), (Dim::D3, Some("bracket.stl")));
    assert_eq!(node("import(\"logo.svg\");").dim, Dim::D2);
    expect_err("import(\"notes.txt\");", ErrorKind::Type, 1, &["import"]);
    let s = ev("raw = scan(\"vat.stl\", rotate = [0.4, 0, 91.2], move = [-12.1, 3, 0]);\npart(\"Scan\", ref = true) show(raw);\npart(\"Body\") cube(1);");
    let p = s.part("Scan").unwrap();
    assert!(p.reference);
    assert_eq!(p.node.op, "show");
    // a scan is never a solid
    expect_err("raw = scan(\"vat.stl\");\ndifference() { cube(5); show(raw); }", ErrorKind::Geometry, 2, &["a scan is never a solid"]);
    expect_err("raw = scan(\"vat.stl\");\ntranslate(raw) cube(1);", ErrorKind::Type, 2, &["translate"]);
    // geometry that needs an unknown value fails to build, and says why
    expect_err("raw = scan(\"vat.stl\");\npost = fit_circle(raw, z = 40);\ncylinder(h = 5, d = post.d);", ErrorKind::Unknown, 3, &["`d`"]);
    expect_err("raw = scan(\"vat.stl\");\nif (fit_circle(raw).d > 3) cube(1);", ErrorKind::Unknown, 2, &[]);
}

#[test]
fn thread_arguments() {
    let n = node("thread(d = 3, pitch = 0.5, h = 10);");
    assert!(n.args.get("fit").is_none(), "`fit` left out is absent, so the mesher's default applies");
    assert_eq!((n.args.num("starts"), n.args.bool("left"), n.args.bool("internal")), (Some(1.0), false, false));
    assert!(n.args.get("lead_in").is_none());
    let n = node("thread(d = 8, pitch = 1.25, h = 10, fit = 0, internal = true, starts = 2, left = true, lead_in = 0.5);");
    assert_eq!((n.args.num("fit"), n.args.num("starts"), n.args.bool("left")), (Some(0.0), Some(2.0), true));
    assert_eq!(n.args.vec2("lead_in"), Some([0.5, 0.5]));
    assert_eq!(node("thread(d = 8, pitch = 1, h = 10, lead_in = [0.4, 0]);").args.vec2("lead_in"), Some([0.4, 0.0]));
    assert_eq!(node("thread(d = 8, pitch = 1, h = 10, fit = -0.05);").args.num("fit"), Some(-0.05));
    expect_err("thread(d = 8, pitch = 1, h = 10, lead_in = [-1, 0]);", ErrorKind::Type, 1, &["`lead_in`"]);
    expect_err("thread(d = 8, pitch = 1, h = 2, lead_in = 1.5);", ErrorKind::Type, 1, &["lead-ins need 3 mm together, but `h` is 2"]);
    expect_err("thread(d = 8, pitch = 1, h = 10, starts = 0);", ErrorKind::Type, 1, &["`starts`"]);
    expect_err("thread(d = 8, pitch = 1, h = 10, starts = 100);", ErrorKind::Type, 1, &["1 to 64"]);
}

#[test]
fn unsupported_text_options_are_errors() {
    ev("linear_extrude(1) text(\"Hi\", size = 5, font = \"Arial\", halign = \"center\");");
    expect_err("text(\"Hi\", language = \"en\");", ErrorKind::Arguments, 1, &["text: `language=` is not supported yet"]);
    expect_err("text(\"Hi\", script = \"latin\");", ErrorKind::Arguments, 1, &["text: `script=` is not supported yet"]);
}

#[test]
fn background_shapes_keep_their_transforms() {
    let s = ev("translate([5, 0, 0]) { cube(1); %sphere(1); }");
    assert_eq!(s.parts[0].node.children.len(), 1);
    assert_eq!((s.background[0].op, s.background[0].children[0].op), ("translate", "sphere"));
    assert_eq!(s.background[0].args.vec3("v"), Some([5.0, 0.0, 0.0]));
    // also inside a part, a module and a boolean
    let s = ev("module ghost() %cube(2);\npart(\"A\") translate([1, 0, 0]) rotate(45) difference() { cube(1); ghost(); sphere(0.2); }");
    let b = &s.background[0];
    assert_eq!((b.op, b.children[0].op, b.children[0].children[0].op), ("translate", "rotate", "cube"));
    assert_eq!(s.part("A").unwrap().node.children[0].children[0].children.len(), 2, "the ghost is not part of the difference");
    // and around a part
    let s = ev("translate([0, 0, 3]) { part(\"A\") cube(1); %cube(9); }");
    assert_eq!((s.background[0].op, s.background[0].args.vec3("v")), ("translate", Some([0.0, 0.0, 3.0])));
}

#[test]
fn sweep_knows_a_helix_path() {
    // the path straight from helix(): the node also carries the helix parameters
    let n = node("sweep(helix(d = 10, pitch = 2, turns = 3)) square(1, center = true);");
    assert_eq!(n.args.nums("helix"), Some(&[10.0, 2.0, 3.0][..]));
    assert!(matches!(n.args.get("path"), Some(Value::Mat(m)) if m.cols == 3 && m.rows() > 30));
    // through a variable, a module argument and a named argument
    let n = node("h = helix(10, 2, -1.5);\nmodule spring(p) sweep(path = p) circle(0.5);\nspring(h);");
    assert_eq!(n.args.nums("helix"), Some(&[10.0, 2.0, -1.5][..]));
    // any other path, also one computed from a helix, is plain points
    assert!(node("sweep([[0, 0, 0], [0, 0, 5], [5, 0, 9]]) circle(0.5);").args.get("helix").is_none());
    assert!(node("h = helix(10, 2, 3);\nsweep([for (p = h) p + [0, 0, 1]]) circle(0.5);").args.get("helix").is_none());
    assert!(node("h = helix(10, 2, 3);\nsweep(concat(h, [[5, 0, 20]])) circle(0.5);").args.get("helix").is_none());
    // and it still reads like a list of points
    let s = ev("h = helix(d = 10, pitch = 2, turns = 3, $fn = 8);\nn = len(h);\nlast = h[n - 1];\nfs = along(h, 4);\nleft = helix(10, 2, -1, $fn = 4);\ncube(1);");
    assert_eq!(s.global("n"), Some(Value::Num(25.0)));
    assert_eq!(s.global("last").unwrap().repr(), "[5, 0, 6]");
    assert_eq!(s.global("fs").unwrap().len(), Some(4));
    // negative turns wind clockwise and still climb
    let l = s.global("left").unwrap();
    let p = l.get(1).unwrap().as_nums().unwrap().to_vec();
    assert!(p[0].abs() < 1e-12 && (p[1] + 5.0).abs() < 1e-12 && (p[2] - 0.5).abs() < 1e-12, "{p:?}");
}

#[test]
fn parameters_have_descriptions_and_the_design_has_a_header() {
    let src = "// Requirements:\n//   box for a sensor, 80 x 50 x 30\n//\n// Decisions:\n//   lid lifts off; M3 screws\n\nwall = 2;            // wall thickness, mm\nsize = [80, 50,\n        30];         // outer size\nname = \"a // b\";   /// label; shown on the lid\nplain = 1;\n// a comment line of its own\nnext = 2;\n$fn = 32; // smooth\ncube(size);";
    let s = ev(src);
    assert_eq!(s.header, "Requirements:\n  box for a sensor, 80 x 50 x 30\n\nDecisions:\n  lid lifts off; M3 screws");
    let d = |n: &str| s.parameters.iter().find(|p| p.name == n).unwrap().description.clone();
    assert_eq!(d("wall").as_deref(), Some("wall thickness, mm"));
    assert_eq!(d("size").as_deref(), Some("outer size"), "the comment after the `;` of a statement over several lines");
    assert_eq!(d("name").as_deref(), Some("label; shown on the lid"), "`//` inside a string is not a comment");
    assert_eq!(d("plain"), None);
    assert_eq!(d("next"), None);
    assert_eq!(d("$fn").as_deref(), Some("smooth"));
    assert_eq!(ev("cube(1);").header, "");
    assert_eq!(ev("/* Requirements:\n * fits M3\n */\ncube(1);").header, "Requirements:\nfits M3");
    assert_eq!(ev("\n\n// one line\ncube(1); // not this").header, "one line");
}
