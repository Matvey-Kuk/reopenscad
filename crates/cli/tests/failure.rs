//! A failed boolean is reported with both operands' source lines and the joint's name.

mod common;
use common::*;
use reopenscad::build::mesher::bool_error;
use reopenscad::report::failure_lines;
use reopenscad::session::{build_failure, RunOptions, Session};
use reopenscad_geom::{boolean, Mesh, Op};

/// A box of the given corner and size, every triangle from source `src`.
fn boxed(lo: [f64; 3], s: f64, src: u32) -> Mesh {
    let v = |i: usize| [lo[0] + s * (i & 1) as f64, lo[1] + s * ((i >> 1) & 1) as f64, lo[2] + s * ((i >> 2) & 1) as f64];
    let tris: Vec<[u32; 3]> = vec![[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]];
    Mesh { verts: (0..8).map(v).collect(), src: vec![src; tris.len()], tris }
}

#[test]
fn a_failed_boolean_names_both_operands_and_the_joint() {
    let d = Dir::new("boolfail");
    let f = d.write(
        "j.reopenscad",
        "part(\"Case\")\n    cube(20);\njoint(\"screw\", at=frame([10, 10, 20], [0, 0, 0])) {\n    cut(\"Case\")\n        cylinder(h=10, d=3);\n}\n",
    );
    let session = Session::open(&f, false, Some(1));
    let scene = session.evaluate(&RunOptions::default()).ok().expect("the design evaluates");
    let case_src = scene.parts[0].node.src;
    let cut = &scene.joints[0].ops[0].node;

    // the cutter has lost a triangle: it is not a closed solid, so the kernel must refuse it
    let good = boxed([0.0; 3], 20.0, case_src);
    let mut open = boxed([5.0, 5.0, 15.0], 10.0, cut.src);
    open.tris.pop();
    open.src.pop();
    let e = boolean(&good, &open, Op::Difference).expect_err("an open operand must fail");
    let mut err = bool_error(&e, cut.src);
    err.part = Some("Case".into());
    err.joint = Some("screw".into());
    let lines = failure_lines(&build_failure(&err, &scene));
    let text = lines.join("\n");
    println!("{text}");
    assert!(lines[0].starts_with("  error  difference failed: the second operand is not a valid solid: "), "{text}");
    assert!(lines[0].contains("(part \"Case\", joint \"screw\")"), "{text}");
    assert!(lines[0].contains(" at ["), "the message points at a place in mm: {text}");
    assert!(lines[0].ends_with("j.reopenscad:5") || lines[0].ends_with("j.reopenscad:4"), "{text}");
    assert!(lines.iter().any(|l| l.contains("first operand") && l.ends_with("j.reopenscad:2")), "{text}");
    assert!(lines.iter().any(|l| l.contains("second operand") && l.ends_with("j.reopenscad:5")), "{text}");
}
