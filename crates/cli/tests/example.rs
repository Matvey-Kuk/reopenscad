//! The README's example, run through the real binary.

mod common;
use common::*;

/// `reopenscad check case.reopenscad` must print exactly what the README shows.
#[test]
fn readme_example_behaves_as_documented() {
    let d = Dir::new("example");
    let f = d.write("case.reopenscad", EXAMPLE);
    let o = run(&["check", &f]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(o.answer(), "PASS  2 parts, 2 of 2 checks passed", "{}", o.show());
    assert_eq!(o.stdout.lines().count(), 1, "a pass is one line: {}", o.show());

    let o = run(&["check", &f, "-D", "wall=1.2"]);
    assert_eq!(o.code, 1, "{}", o.show());
    assert_eq!(o.answer(), "FAIL  2 parts, 1 of 2 checks passed", "{}", o.show());
    let line = o.stdout.lines().nth(1).unwrap_or("");
    assert!(line.starts_with("  fail  walls are printable: thickness 1.2 < 1.6 at ["), "{}", o.show());
    assert!(line.ends_with("   case.reopenscad:23"), "{}", o.show());
}

#[test]
fn example_geometry_is_right() {
    let d = Dir::new("example-geo");
    let f = d.write("case.reopenscad", &example_with("check(volume(\"Case\") > 0, \"has a case\");"));
    let o = run(&["check", &f, "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    // case: 80*50*30 - 76*46*28; lid: 80*50*2 + 75.4*45.4*4 (the plug sits 2 mm inside the plate? no: below it)
    let case = 80.0 * 50.0 * 30.0 - 76.0 * 46.0 * 28.0;
    let lid = 80.0 * 50.0 * 2.0 + 75.4 * 45.4 * 4.0;
    let j = &o.stdout;
    let first = j.find("\"name\":\"Case\"").unwrap();
    let second = j.find("\"name\":\"Lid\"").unwrap();
    assert!((json_num(&j[first..], "volume").unwrap() - case).abs() < 1e-6);
    assert!((json_num(&j[second..], "volume").unwrap() - lid).abs() < 1e-6);
    assert_eq!(json_str(j, "result").as_deref(), Some("pass"));
}

#[test]
fn info_lists_the_example() {
    let d = Dir::new("example-info");
    let f = d.write("case.reopenscad", EXAMPLE);
    let o = run(&["info", &f]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(o.first(), "case.reopenscad  2 parts, 0 joints, 1 state, 2 checks, 3 parameters");
    for needle in ["Requirements: plug-in lid", "  Lid   print=[180, 0, 0]   case.reopenscad:20", "  module case()   case.reopenscad:8", "lid lifts off", "travel(\"Lid\", [0, 0, 20]) >= 20"] {
        assert!(o.stdout.contains(needle), "missing `{needle}` in\n{}", o.stdout);
    }
    let o = run(&["info", &f, "--json", "-D", "wall=3"]);
    assert_eq!(o.code, 0);
    assert!(o.stdout.contains("{\"name\":\"wall\",\"value\":3,\"description\":null,\"overridden\":true,\"line\":4}"), "{}", o.stdout);
    assert!(o.stdout.contains("\"kind\":\"module\",\"name\":\"lid\""));
}
