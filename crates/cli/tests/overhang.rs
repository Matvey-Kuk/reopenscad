//! `overhang()`: what a printer manages is not counted, and the report says which limits it used.

mod common;
use common::*;

const CASES: &str = r#"module portal(span) { difference() { cube([span + 10, 8, 15]); translate([5, -1, -1]) cube([span, 10, 11]); } }
module drilled(d) { difference() { translate([-20, 0, 0]) cube([40, 10, 40]); translate([0, -1, 20]) rotate([-90, 0, 0]) cylinder(d = d, h = 12); } }
part("Bridge10") portal(10);
part("Bridge60") translate([0, 20, 0]) portal(60);
part("Shelf") translate([0, 40, 0]) union() { cube([5, 20, 30]); translate([5, 0, 20]) cube([10, 20, 5]); }
part("Hole4") translate([0, 80, 0]) drilled(4);
part("Hole20") translate([0, 100, 0]) drilled(20);
part("Lean46") translate([0, 120, 0]) rotate([90, 0, 0]) linear_extrude(30) polygon([[0, 0], [10, 0], [10 + 10 * tan(46), 10], [10 + 10 * tan(46), 20], [0, 20]]);
check(overhang("Bridge10") == 0, "10 mm bridge prints");
check(overhang("Bridge60") == 0, "60 mm bridge prints");
check(overhang("Shelf") == 0, "shelf prints");
check(overhang("Hole4") == 0, "4 mm hole prints");
check(overhang("Hole20") == 0, "20 mm hole prints");
check(overhang("Lean46") == 0, "46 degree face prints");
"#;

fn after<'a>(o: &'a Out, start: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = o.stdout.lines().collect();
    let i = lines.iter().position(|l| l.trim_start().starts_with(start)).unwrap_or_else(|| panic!("no line `{start}`\n{}", o.show()));
    lines[i..].iter().copied().take_while(|l| *l == lines[i] || l.starts_with("        ")).collect()
}

#[test]
fn bridges_and_small_holes_are_not_counted_and_the_rest_is_named() {
    let d = Dir::new("overhang");
    let f = d.write("cases.reopenscad", CASES);
    let o = run(&["check", &f, "--all"]);
    assert_eq!((o.code, o.answer().as_str()), (1, "FAIL  6 parts, 2 of 6 checks passed"), "{}", o.show());
    // what passes says what was not counted
    assert_eq!(
        after(&o, "pass  10 mm bridge prints"),
        [
            "  pass  10 mm bridge prints: overhang 0 == 0   cases.reopenscad:9",
            "        \"Bridge10\", printed with its -Z side on the bed, needs no supports; counted: bridges over 10 mm ($bridge), round holes over 5 mm ($hole); not counted: 1 bridge up to 10 mm",
        ],
        "{}",
        o.show()
    );
    assert_eq!(after(&o, "pass  4 mm hole prints")[1], "        \"Hole4\", printed with its -Z side on the bed, needs no supports; counted: bridges over 10 mm ($bridge), round holes over 5 mm ($hole); not counted: the roof of 1 hole up to 4 mm", "{}", o.show());
    // what fails names the part, the pose, the regions and the limits
    assert_eq!(
        after(&o, "fail  60 mm bridge prints"),
        [
            "  fail  60 mm bridge prints: overhang 480 != 0   cases.reopenscad:10",
            "        \"Bridge60\", printed with its -Z side on the bed, needs supports: 480 mm² lean more than 45° from vertical (the default; $overhang sets another), in 1 region",
            "        overhang 480 mm², 90° from vertical, 10 mm above the bed at [35.0, 24.0, 10.0], 60 x 8 x 0 mm",
            "        counted: bridges over 10 mm ($bridge), round holes over 5 mm ($hole)",
        ],
        "{}",
        o.show()
    );
    assert!(after(&o, "fail  shelf prints")[0].contains("overhang 200 != 0"), "{}", o.show());
    assert!(after(&o, "fail  20 mm hole prints")[0].contains("overhang 144.9084 != 0"), "{}", o.show());
    assert!(after(&o, "fail  46 degree face prints")[2].contains("46° from vertical, 0 mm above the bed"), "{}", o.show());

    // $bridge and $hole move the limits, in the file or with -D; 0 counts every one
    let o = run(&["check", &f, "--all", "-D", "$bridge=60", "-D", "$hole=20.5"]);
    assert_eq!(o.answer(), "FAIL  6 parts, 4 of 6 checks passed", "{}", o.show());
    assert!(after(&o, "pass  60 mm bridge prints")[1].ends_with("counted: bridges over 60 mm ($bridge), round holes over 20.5 mm ($hole); not counted: 1 bridge up to 60 mm"), "{}", o.show());
    assert!(after(&o, "pass  20 mm hole prints")[1].contains("not counted: the roof of 1 hole up to 18.8 mm"), "{}", o.show());
    let o = run(&["check", &f, "--all", "-D", "$bridge=0", "-D", "$hole=0"]);
    assert_eq!(o.answer(), "FAIL  6 parts, 0 of 6 checks passed", "{}", o.show());
    assert!(after(&o, "fail  10 mm bridge prints")[0].contains("overhang 80 != 0"), "{}", o.show());
    assert!(after(&o, "fail  4 mm hole prints").last().unwrap().ends_with("counted: every bridge ($bridge = 0), every round hole ($hole = 0)"), "{}", o.show());
    let g = d.write("set.reopenscad", &format!("$bridge = 9;\n{CASES}"));
    let o = run(&["check", &g]);
    assert!(o.stdout.contains("10 mm bridge prints: overhang 80 != 0") && o.stdout.contains("counted: bridges over 9 mm ($bridge)"), "{}", o.show());
    // a wrong value is an error at its line
    let g = d.write("wrong.reopenscad", &format!("$hole = -1;\n{CASES}"));
    let o = run(&["check", &g]);
    assert!(o.code == 2 && o.stdout.contains("`$hole` is the largest round hole with a level axis whose roof prints without support, in mm (default 5; 0 counts every one), got number -1") && o.stdout.contains("wrong.reopenscad:1"), "{}", o.show());

    // JSON: `hangs` keeps its form and gains the limits and what was left out; a check of which
    // nothing hangs lists what was managed
    let o = run(&["check", &f, "--json"]);
    let at = |label: &str| &o.stdout[o.stdout.find(label).unwrap_or_else(|| panic!("{label}\n{}", o.show()))..];
    let failed = at("60 mm bridge prints");
    assert!(failed.contains("\"hangs\":[{\"part\":\"Bridge60\",\"pose\":\"with its -Z side on the bed\",\"down\":[0,0,-1],\"angle\":45,\"area\":480,\"count\":1,\"regions\":[{\"at\":[35,24,10],\"size\":[60,8,0],\"area\":480,\"angle\":90,\"height\":10}],\"limits\":{\"angle\":45,\"bridge\":10,\"hole\":5,\"line\":0.4},\"excused\":{\"bridges\":0,"), "{}", o.show());
    let passed = at("10 mm bridge prints");
    assert!(passed.contains("\"hangs\":[],\"managed\":[{\"part\":\"Bridge10\",") && passed.contains("\"area\":0,\"count\":0,\"regions\":[],\"limits\":{\"angle\":45,\"bridge\":10,\"hole\":5,\"line\":0.4},\"excused\":{\"bridges\":1,\"bridge_area\":80,\"longest_bridge\":10,\"holes\":0,"), "{}", o.show());
}
