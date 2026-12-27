//! `part(hidden=true)` and `state(show=)`: two versions of a part in one place.

mod common;
use common::*;

const DESIGN: &str = "part(\"Base\") cube([20, 20, 5]);\npart(\"Arm\") translate([0, 0, 5]) cube([20, 10, 5]);\npart(\"Arm, old\", hidden=true) translate([0, 0, 5]) cube([20, 20, 5]);\nstate(\"before\", show=[\"Arm, old\"]) hide(\"Arm\");\nstate(\"apart\") move(\"Arm\", [0, 0, 20]);\ncheck(overlaps() == 0, \"nothing overlaps\");\n";

#[test]
fn an_alternative_is_only_there_where_it_is_shown() {
    let d = Dir::new("alternative");
    let f = d.write("a.reopenscad", DESIGN);
    let o = run(&["check", &f]);
    assert!(o.code == 0, "the two arms never meet: {}", o.show());
    // it is tested in the state that shows it
    let f = d.write("b.reopenscad", &DESIGN.replace("[0, 0, 5]) cube([20, 20, 5])", "[0, 0, 4]) cube([20, 20, 5])"));
    let o = run(&["check", &f]);
    assert!(o.code == 1 && o.stdout.contains("\"Arm, old\"") && o.stdout.contains("in state \"before\""), "{}", o.show());
    // and both can be measured
    let f = d.write("c.reopenscad", &format!("{DESIGN}check(volume(\"Arm\") < volume(\"Arm, old\"), \"lighter\");\n"));
    assert_eq!(run(&["check", &f]).code, 0);
    let o = run(&["info", &f]);
    assert!(o.stdout.contains("show Arm, old, hide Arm"), "{}", o.show());
}

#[test]
fn an_alternative_is_exported_only_by_name() {
    let d = Dir::new("alternative-export");
    let f = d.write("a.reopenscad", DESIGN);
    let o = run(&["export", &f, "-o", &d.path("all.stl")]);
    assert!(o.code == 0 && d.exists("all-Arm.stl") && !o.stdout.contains("Arm, old"), "{}", o.show());
    let o = run(&["export", &f, "-o", &d.path("all.3mf")]);
    assert!(o.code == 0 && o.stdout.contains("Arm") && !o.stdout.contains("Arm, old"), "{}", o.show());
    let o = run(&["render", &f, "--print", "-o", &d.path("p.png")]);
    assert!(o.code == 0 && o.stdout.contains("2 parts"), "{}", o.show());
    let o = run(&["export", &f, "--part", "Arm, old", "-o", &d.path("old.stl")]);
    assert!(o.code == 0 && d.exists("old.stl") && o.stdout.contains("20.0 × 20.0 × 5.0"), "{}", o.show());
}

#[test]
fn wrong_uses_are_named() {
    let d = Dir::new("alternative-wrong");
    for (from, to, say) in [("show=[\"Arm, old\"]", "show=[\"Arm\"]", "there anyway"), ("show=[\"Arm, old\"]", "show=[\"Arm, odl\"]", "Arm, old"), ("show=[\"Arm, old\"]", "show=3", "show= takes names"), ("state(\"before\"", "state(\"assembled\"", "hidden=true")] {
        let f = d.write("a.reopenscad", &DESIGN.replace(from, to));
        let o = run(&["check", &f]);
        assert!(o.code == 2 && o.show().contains(say), "{to}: {}", o.show());
    }
}
