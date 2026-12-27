//! `assembly()`: a name for several parts, and nothing else about them changes.

mod common;
use common::*;

const GROUPED: &str = r#"
$material = material("PETG", walls=3, infill=40);
part("Base") cube([40, 40, 2]);
assembly("Gears") {
    part("Sun") translate([0, 0, 5]) cube(10);
    assembly("Carrier set") {
        for (i = [1:2]) part(str("Pin ", i)) translate([20 * i, 0, 5]) cube(5);
        part("Screw", ref=true) translate([0, 20, 5]) cube(4);
    }
    part("Sun, old", hidden=true) translate([0, 0, 5]) cube(8);
}
state("lifted") move("Gears", [0, 0, 30]);
state("turned") move("Gears", around=frame([0, 0, 0]), angle=90);
state("base only") hide("Gears");
state("before", show=["Gears"]) hide("Sun");
check(gap("Base", "Sun") >= 30, "lifted", state="lifted");
check(gap("Sun", "Pin 1") >= 9, "rigid", state="turned");
animation("showcase") { shot(state="assembled"); shot(1, hide=["Carrier set"]); shot(1, hide=[]); }
"#;

#[test]
fn a_group_moves_hides_and_weighs_as_one() {
    let d = Dir::new("assembly");
    let f = d.write("a.reopenscad", GROUPED);
    let o = run(&["check", &f]);
    assert_eq!(o.code, 0, "{}", o.show());
    let number = |e: &str, state: &str| {
        let o = run(&["measure", &f, e, "--state", state]);
        o.answer().split_whitespace().rev().find_map(|w| w.parse::<f64>().ok()).unwrap_or_else(|| panic!("{e}: {}", o.show()))
    };
    // turned about one axis, the distance inside the group stays
    assert_eq!(number("gap(\"Sun\", \"Pin 2\")", "assembled"), number("gap(\"Sun\", \"Pin 2\")", "turned"));
    let sum = number("mass(\"Sun\") + mass(\"Pin 1\") + mass(\"Pin 2\")", "assembled");
    // the bought screw has no material: the group's mass is not known, and it says why
    let o = run(&["measure", &f, "mass(\"Gears\")"]);
    assert!(o.show().contains("Screw"), "{}", o.show());
    let f = d.write("b.reopenscad", &GROUPED.replace("part(\"Screw\", ref=true)", "part(\"Screw\", hidden=true)"));
    let o = run(&["measure", &f, "mass(\"Gears\")"]);
    let all = o.answer().split_whitespace().rev().find_map(|w| w.parse::<f64>().ok()).unwrap_or_else(|| panic!("{}", o.show()));
    assert!((all - sum).abs() < 1e-3, "{all} {sum}");
}

#[test]
fn the_command_line_and_json_know_groups() {
    let d = Dir::new("assembly-cli");
    let f = d.write("a.reopenscad", GROUPED);
    let o = run(&["info", &f, "--json"]);
    assert!(o.stdout.contains(r#""assembly":["Gears","Carrier set"]"#), "{}", o.show());
    assert!(o.stdout.contains(r#""name":"Gears","parent":null,"path":["Gears"],"children":["Carrier set"],"parts":["Sun","Sun, old"],"all_parts":["Sun","Sun, old","Pin 1","Pin 2","Screw"],"bounds":[[0,0,5],[45,24,15]]"#), "{}", o.show());
    let o = run(&["info", &f]);
    assert!(o.stdout.contains("assemblies") && o.stdout.contains("Sun, Sun, old, [Carrier set]"), "{}", o.show());
    let o = run(&["export", &f, "--part", "Gears", "-o", &d.path("g.3mf")]);
    assert!(o.code == 0 && o.stdout.contains("Sun + Pin 1 + Pin 2,"), "{}", o.show());
    let o = run(&["render", &f, "--part", "Carrier set", "-o", &d.path("g.png")]);
    assert!(o.code == 0 && o.stdout.contains("3 parts"), "{}", o.show());
}

#[test]
fn mistakes_with_groups_are_named() {
    let d = Dir::new("assembly-wrong");
    for (text, say) in [
        ("assembly(\"A\") { part(\"A\") cube(1); }", "already the name of an assembly"),
        ("part(\"A\") cube(1); assembly(\"A\") { part(\"B\") cube(1); }", "already the name of a part"),
        ("assembly(\"A\") { part(\"B\") cube(1); } assembly(\"A\") { part(\"C\") cube(1); }", "already exists"),
        ("assembly(\"A\") { cube(1); }", "in no part"),
        ("assembly(\"A\") { x = 1; }", "has no part in it"),
        ("part(\"P\") assembly(\"A\") { part(\"B\") cube(1); }", "it must stand on its own"),
        ("assembly(\"A\") { part(\"B\") cube(1); } joint(\"j\") cut(\"A\") cube(1);", "which is an assembly; name one of its parts: \"B\""),
        ("assembly(\"A\") { part(\"B\") cube(1); } part(\"C\") cube(1); check(gap(\"A\", \"C\") > 1);", "is an assembly, and this measures one part"),
        ("assembly(\"Gears\") { part(\"B\") cube(1); } state(\"s\") hide(\"Gear\");", "did you mean"),
        ("assembly(\"A\") { part(\"B\") cube(1); } state(\"s\", show=[\"A\"]) { }", "no part with hidden=true"),
    ] {
        let f = d.write("a.reopenscad", text);
        let o = run(&["check", &f]);
        assert!(o.code == 2 && o.show().contains(say), "{text}: {}", o.show());
    }
}
