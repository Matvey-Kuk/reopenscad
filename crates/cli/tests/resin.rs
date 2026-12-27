//! Resins: solid parts without print settings, solved by the real engine.

mod common;
use common::*;

const PART: &str = "part(\"Tab\", material=MAT) cube([30, 8, 4]);\n$grid = 1;\nloads(\"push\", lasting=\"short\") {\n    fix(\"Tab\", in=[[0, 0, 0], [0, 8, 4]]);\n    force(\"Tab\", [0, 0, -5], in=[[25, 0, 4], [30, 8, 4]]);\n}\n";

#[test]
fn a_resin_part_is_solved_without_print_settings() {
    let d = Dir::new("resin");
    // spaces and capitals do not matter
    let f = d.write("a.reopenscad", &(PART.replace("MAT", "material(\"alpha grey\")") + "check(deflection(\"Tab\", setup=\"push\") <= 1, \"stiff\");\n"));
    let o = run(&["check", &f, "--all"]);
    assert!(o.code == 0 && o.stdout.contains("pass  stiff"), "{}", o.show());
}

#[test]
fn a_resin_takes_no_print_settings() {
    let d = Dir::new("resin-print");
    let f = d.write("a.reopenscad", &PART.replace("MAT", "material(\"Alpha Grey\", infill=40, walls=3)"));
    let o = run(&["check", &f]);
    assert!(o.code == 2 && o.show().contains("is a resin") && o.show().contains("leave out `infill=`"), "{}", o.show());
}
