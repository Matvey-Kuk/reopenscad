//! `check`: answers, exit codes, collisions, joints, states, sweeps, JSON.

mod common;
use common::*;

#[test]
fn pass_fail_and_unknown_set_the_exit_code() {
    let d = Dir::new("codes");
    let f = d.write("box.reopenscad", "side = 10;\npart(\"Box\") cube(side);\ncheck(volume(\"Box\") >= 1000, \"big enough\");\n");
    let o = run(&["check", &f]);
    assert_eq!((o.code, o.answer().as_str()), (0, "PASS  1 part, 1 of 1 check passed"), "{}", o.show());

    let o = run(&["check", &f, "-D", "side=9"]);
    assert_eq!(o.code, 1, "{}", o.show());
    assert_eq!(o.answer(), "FAIL  1 part, 0 of 1 check passed");
    assert_eq!(o.stdout.lines().nth(1).unwrap(), "  fail  big enough: volume 729 < 1000   box.reopenscad:3");

    // a file without checks passes if it builds
    let f = d.write("plain.reopenscad", "cube(10);\n");
    let o = run(&["check", &f]);
    assert_eq!((o.code, o.answer().as_str()), (0, "PASS  1 part, no checks"), "{}", o.show());
}

#[test]
fn errors_in_the_design_exit_2_with_a_line() {
    let d = Dir::new("errors");
    let f = d.write("bad.reopenscad", "size = [10, 10, 10];\ncube(sizee);\n");
    let o = run(&["check", &f]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert_eq!(o.answer(), "ERROR  did not build");
    assert!(o.stdout.contains("bad.reopenscad:2"), "{}", o.show());
    assert!(o.stdout.contains("did you mean `size`"), "{}", o.show());
    assert!(o.stderr.contains("| cube(sizee);"), "the source line goes to stderr: {}", o.show());

    // a misspelled part in a check stops the build
    let f = d.write("typo.reopenscad", "part(\"Lid\") cube(10);\ncheck(volume(\"Ldi\") > 1, \"x\");\n");
    let o = run(&["check", &f]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("there is no part \"Ldi\"") && o.stdout.contains("did you mean") && o.stdout.contains("typo.reopenscad:2"), "{}", o.show());

    // --json keeps stdout a single JSON object
    let o = run(&["check", &f, "--json"]);
    assert_eq!(o.code, 2);
    assert!(o.stdout.starts_with("{\"command\":\"check\"") && o.stdout.contains("\"result\":\"error\"") && o.stdout.contains("\"line\":2"), "{}", o.show());
    assert_eq!(o.stdout.lines().count(), 1);
}

#[test]
fn bad_usage_exits_3() {
    let d = Dir::new("usage");
    let f = d.write("a.reopenscad", "cube(1);\n");
    for args in [vec!["check"], vec!["check", "/nonexistent/x.reopenscad"], vec!["check", &f, "--jsno"], vec!["check", &f, "-D", "novalue"], vec!["frobnicate"], vec![], vec!["check", &f, "--part", "Nope"], vec!["check", &f, "--state", "nope"], vec!["export", &f], vec!["export", &f, "-o", "x.obj"]] {
        let o = run(&args);
        assert_eq!(o.code, 3, "{args:?}: {}", o.show());
        assert!(o.stdout.is_empty(), "usage errors go to stderr: {}", o.show());
        assert!(!o.stderr.is_empty());
    }
    let o = run(&["check", &f, "--jsno"]);
    assert!(o.stderr.contains("did you mean `--json`"), "{}", o.show());
}

#[test]
fn overlaps_counts_the_pairs_that_share_volume_and_only_when_asked() {
    let d = Dir::new("overlap");
    let src = "part(\"A\") cube(10);\npart(\"B\") translate([8, 0, 0]) cube(10);\npart(\"C\") translate([30, 0, 0]) cube(10);\n";
    // nothing is tested that the file does not ask for
    let f = d.write("o.reopenscad", src);
    let o = run(&["check", &f]);
    assert_eq!((o.code, o.answer().as_str()), (0, "PASS  3 parts, no checks"), "{}", o.show());
    let ask = |args: &str| run(&["check", &d.write("ask.reopenscad", &format!("{src}check(overlaps({args}) == 0, \"clear\");\n"))]);
    let o = ask("");
    assert_eq!((o.code, o.answer().as_str()), (1, "FAIL  3 parts, 0 of 1 check passed"), "{}", o.show());
    let l: Vec<&str> = o.stdout.lines().collect();
    assert!(l[1].starts_with("  fail  clear: overlaps 1 != 0") && l[1].ends_with("ask.reopenscad:4"), "{}", o.show());
    assert_eq!(l[2], "        \"A\" overlaps \"B\": 200 mm³ shared at [9.0, 5.0, 5.0]");
    // some parts, or all but a pair
    for (args, code) in [("parts=[\"A\", \"C\"]", 0), ("parts=[\"A\", \"B\"]", 1), ("except=[\"B\", \"A\"]", 0), ("except=[[\"A\", \"C\"], [\"B\", \"A\"]]", 0), ("except=[\"A\", \"C\"]", 1), ("except=[]", 1)] {
        assert_eq!(ask(args).code, code, "{args}: {}", ask(args).show());
    }
    for (args, say) in [("parts=\"A\"", "no pair to test"), ("parts=[\"A\", \"Bee\"]", "there is no part \"Bee\""), ("except=[\"A\", \"B\", \"C\"]", "pairs of two names"), ("except=3", "takes pairs of names")] {
        let o = ask(args);
        assert!(o.code == 2 && o.show().contains(say), "{args}: {}", o.show());
    }

    // touching is not overlapping
    let f2 = d.write("touch.reopenscad", "part(\"A\") cube(10);\npart(\"B\") translate([10, 0, 0]) cube(10);\ncheck(overlaps() == 0, \"clear\");\n");
    let o = run(&["check", &f2]);
    assert_eq!((o.code, o.answer().as_str()), (0, "PASS  2 parts, 1 of 1 check passed"), "{}", o.show());

    // a gasket is meant to be squeezed
    let f3 = d.write("named.reopenscad", &format!("{src}check(overlap(\"B\", \"A\") <= 250, \"squeeze\");\n"));
    let o = run(&["check", &f3]);
    assert_eq!((o.code, o.answer().as_str()), (0, "PASS  3 parts, 1 of 1 check passed"), "{}", o.show());
}

#[test]
fn states_move_and_hide_parts() {
    let d = Dir::new("states");
    let src = r#"part("Base") cube([20, 20, 5]);
part("Lid") translate([0, 0, 5]) cube([20, 20, 2]);
part("Pin", ref=true) translate([8, 8, 5]) cube([4, 4, 10]);
state("shut") hide("Pin");
state("lifted") move("Lid", [0, 0, 30]);
state("swung") move("Lid", around=frame([0, 0, 5], [0, 90, 0]), angle=90);
check(bounds("Lid")[0].z == 35, "lifted clear", state="lifted");
check(bounds("Lid")[0].z == 5, "assembled height");
check(overlaps() == 0, "clear everywhere");
check(overlaps() == 0, "clear when shut", state="shut");
check(overlaps() == 0, "clear when swung", state="swung");
"#;
    let f = d.write("s.reopenscad", src);
    let o = run(&["check", &f]);
    // the pin runs through the lid when assembled and when the lid swings; not when hidden or lifted
    assert_eq!(o.code, 1, "{}", o.show());
    assert_eq!(o.answer(), "FAIL  3 parts, 4 of 5 checks passed", "{}", o.show());
    assert!(o.stdout.contains("clear everywhere: overlaps 1 != 0") && o.stdout.contains("\n        \"Lid\" overlaps \"Pin\": 32 mm³ shared at [10.0, 10.0, 6.0]"), "{}", o.show());
    assert!(!o.stdout.contains("in state"), "{}", o.show());

    // --state limits what is listed, never the verdict
    let o = run(&["check", &f, "--state", "lifted"]);
    assert_eq!(o.code, 1);
    assert!(o.stdout.contains("1 more problem not shown"), "{}", o.show());

    let o = run(&["measure", &f, "bounds(\"Lid\")", "--state", "swung"]);
    assert_eq!(o.code, 0, "{}", o.show());
    // turning about the frame's Z axis (the world X direction... the frame is rotated 90 about Y, so its Z points along +X)
    assert_eq!(o.stdout.trim(), "bounds(\"Lid\") = [[0, -2, 5], [20, 0, 25]]", "{}", o.show());
}

const JOINTS: &str = r#"corners = [frame([5, 5, 0], [0, 0, 0]), frame([35, 5, 0], [0, 0, 0])];
part("Case") cube([40, 10, 10]);
part("Lid") translate([0, 0, 10]) cube([40, 10, 2]);
joint("Screws", at=corners) {
    add("Case") translate([0, 0, 10]) cylinder(h=2, d=6, $fn=16);
    cut("Lid") translate([0, 0, 10]) cylinder(h=2, d=6, $fn=16);
    cut("Case") cylinder(h=12, d=2, $fn=8);
}
joint("Vent") cut("Case") translate([20, 5, 5]) cube([4, 20, 4], center=true);
check(volume("Case") > 0, "case exists");
check(overlaps() == 0, "the boss fills the hole in the lid exactly");
"#;

fn polygon_area(n: f64, d: f64) -> f64 {
    n / 2.0 * (d / 2.0) * (d / 2.0) * (2.0 * std::f64::consts::PI / n).sin()
}

#[test]
fn joints_add_and_cut_at_every_frame_in_any_order() {
    let d = Dir::new("joints");
    let f = d.write("j.reopenscad", JOINTS);
    let o = run(&["check", &f, "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let j = &o.stdout;
    let boss = polygon_area(16.0, 6.0) * 2.0;
    let hole = polygon_area(8.0, 2.0) * 12.0;
    let case = 4000.0 + 2.0 * boss - 2.0 * hole - 4.0 * 10.0 * 4.0;
    let lid = 800.0 - 2.0 * boss;
    let vol = |name: &str, j: &str| json_num(&j[j.find(&format!("\"name\":\"{name}\"")).unwrap()..], "volume").unwrap();
    assert!((vol("Case", j) - case).abs() < 1e-6, "case {} vs {case}", vol("Case", j));
    assert!((vol("Lid", j) - lid).abs() < 1e-6, "lid {} vs {lid}", vol("Lid", j));

    // the same joints written in the other order, and the operations inside reversed
    let swapped = r#"corners = [frame([35, 5, 0], [0, 0, 0]), frame([5, 5, 0], [0, 0, 0])];
part("Lid") translate([0, 0, 10]) cube([40, 10, 2]);
part("Case") cube([40, 10, 10]);
joint("Vent") cut("Case") translate([20, 5, 5]) cube([4, 20, 4], center=true);
joint("Screws", at=corners) {
    cut("Case") cylinder(h=12, d=2, $fn=8);
    cut("Lid") translate([0, 0, 10]) cylinder(h=2, d=6, $fn=16);
    add("Case") translate([0, 0, 10]) cylinder(h=2, d=6, $fn=16);
}
check(volume("Case") > 0, "case exists");
"#;
    let g = d.write("k.reopenscad", swapped);
    let o2 = run(&["check", &g, "--json", "--no-cache"]);
    assert_eq!(o2.code, 0, "{}", o2.show());
    for name in ["Case", "Lid"] {
        assert_eq!(vol(name, j).to_bits(), vol(name, &o2.stdout).to_bits(), "{name}: the order of joints must not matter");
        let tri = |j: &str| json_num(&j[j.find(&format!("\"name\":\"{name}\"")).unwrap()..], "triangles");
        assert_eq!(tri(j), tri(&o2.stdout));
    }
}

#[test]
fn joints_reject_missing_and_reference_parts() {
    let d = Dir::new("jointerr");
    let f = d.write("a.reopenscad", "part(\"Case\") cube(10);\njoint(\"J\") cut(\"Cse\") cube(2);\n");
    let o = run(&["check", &f]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("\"Cse\", which does not exist") && o.stdout.contains("a.reopenscad:2"), "{}", o.show());
    let f = d.write("b.reopenscad", "part(\"Scan\", ref=true) cube(10);\njoint(\"J\") cut(\"Scan\") cube(2);\n");
    let o = run(&["check", &f]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("`ref` part"), "{}", o.show());
    // a part with nothing left is an error, not an empty file
    let f = d.write("c.reopenscad", "part(\"Gone\") cube(10);\njoint(\"J\") cut(\"Gone\") translate([-1, -1, -1]) cube(12);\n");
    let o = run(&["check", &f]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("part \"Gone\" has no geometry") && o.stdout.contains("c.reopenscad:1"), "{}", o.show());
}

#[test]
fn a_range_gives_a_table_of_margins() {
    let d = Dir::new("sweep");
    let f = d.write("box.reopenscad", "side = 10;\npart(\"Box\") cube(side);\ncheck(volume(\"Box\") >= 500, \"big enough\");\ncheck(side < 11, \"fits\");\n");
    let o = run(&["check", &f, "-D", "side=7:1:9"]);
    assert_eq!(o.code, 1, "{}", o.show());
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert!(lines[0].starts_with("FAIL  side = 7:1:9: 2 of 3 values pass, "), "{}", o.show());
    // one row per value: what fails and the check nearest to flipping
    assert_eq!(lines[1], "  side  result  failing  unknown  tightest  check");
    assert_eq!(lines[2], "  7     FAIL    1        0        -157      big enough");
    assert_eq!(lines[3], "  8     pass    0        0        +3        fits");
    assert_eq!(lines[4], "  9     pass    0        0        +2        fits");
    // then only the check that changes; `fits` passes everywhere and is left out
    assert_eq!(lines[5], "  checks that fail or change (1 of 2); columns are side; + passes by, - fails by:");
    assert_eq!(lines[6].split_whitespace().collect::<Vec<_>>(), ["7", "8", "9"]);
    assert_eq!(lines[7], "  big enough  -157  +12  +229");
    assert_eq!(lines.len(), 8, "{}", o.show());
    // progress is on stderr, one line per value
    assert_eq!(o.stderr.lines().filter(|l| l.trim_start().starts_with("side = ")).count(), 3, "{}", o.show());

    let o = run(&["check", &f, "-D", "side=8:1:9", "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.contains("\"sweep\":{\"name\":\"side\",\"range\":\"8:1:9\",\"values\":2,\"passed\":2}"), "{}", o.stdout);
    assert!(o.stdout.contains("\"margin\":12"), "{}", o.stdout);
    assert_eq!(o.stdout.lines().count(), 1);

    // a value that does not build is an error row, and the exit code says so
    let o = run(&["check", &f, "-D", "side=-1:1:1"]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("ERROR") && o.stdout.contains("did not build"), "{}", o.show());
}

#[test]
fn expr_builds_only_the_given_statements() {
    let d = Dir::new("expr");
    let f = d.write("m.reopenscad", "module lid() cube([4, 4, 1]);\nmodule body() cube(sizee);\npart(\"Body\") body();\ncheck(volume(\"Body\") > 0, \"x\");\n");
    // the file itself does not build, but one module of it does
    assert_eq!(run(&["check", &f]).code, 2);
    let o = run(&["check", &f, "--expr", "lid();", "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(json_num(&o.stdout, "volume"), Some(16.0));
    assert_eq!(json_num(&o.stdout, "checks"), Some(0.0));
}

#[test]
fn json_is_complete_and_results_stay_on_stdout() {
    let d = Dir::new("json");
    let f = d.write("j.reopenscad", "echo(\"hello\");\npart(\"A\") color(\"red\") cube(10);\npart(\"B\", print=[90, 0, 0]) translate([8, 0, 0]) cube(10);\ncheck(volume(\"A\") > 2000, \"too small\");\n");
    let o = run(&["check", &f, "--json"]);
    assert_eq!(o.code, 1, "{}", o.show());
    let j = &o.stdout;
    assert_eq!(j.lines().count(), 1);
    for field in [
        "\"command\":\"check\"", "\"result\":\"fail\"", "\"exit_code\":1", "\"seconds\":", "\"summary\":{\"parts\":2,\"checks\":1,\"passed\":0,\"failed\":1,\"unknown\":0}",
        "\"name\":\"A\",\"ref\":false,\"dimension\":3,\"triangles\":12,\"volume\":1000,\"area\":600,\"bounds\":[[0,0,0],[10,10,10]],\"print\":null,\"color\":[1,0,0,1]",
        "\"print\":[90,0,0]", "\"states\":[\"assembled\"]",
        "\"message\":\"too small\",\"status\":\"fail\",\"detail\":\"volume 1000 <= 2000\",\"margin\":-1000,\"at\":null,\"marks\":[],\"state\":\"assembled\",\"condition\":\"volume(\\\"A\\\") > 2000\"", "\"parts\":[\"A\"],\"seconds\":",
        "\"line\":4", "\"errors\":[]",
        "\"echoes\":[{\"text\":\"hello\",\"line\":1}]", "\"timings\":{", "\"error\":null",
    ] {
        assert!(j.contains(field), "missing {field} in\n{j}");
    }
    // text mode: the echo is a diagnostic
    let o = run(&["check", &f]);
    assert!(o.stderr.contains("echo   hello") && !o.stdout.contains("hello"), "{}", o.show());
}

#[test]
fn part_address_and_timeout() {
    let d = Dir::new("misc");
    let f = d.write("p.reopenscad", "part(\"A\") cube(10);\npart(\"B\") translate([20, 0, 0]) cube([1, 2, 3]);\n");
    let o = run(&["check", &format!("{f}#B")]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(o.stdout.lines().nth(1).unwrap(), "  part  B: 1.0 × 2.0 × 3.0 mm, 0.006 cm³, 12 triangles");
    // a revision of a file that is not in git is a build error, not a crash
    let o = run(&["check", &format!("{f}@HEAD")]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("HEAD"), "{}", o.show());

    // an endless design is stopped
    let slow = d.write("slow.reopenscad", "function f(n) = n <= 0 ? 0 : f(n - 1) + f(n - 1);\nx = f(40);\ncube(1);\n");
    let t = std::time::Instant::now();
    let o = run(&["check", &slow, "--timeout", "0.5"]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("timed out after 0.5 s"), "{}", o.show());
    assert!(t.elapsed().as_secs_f64() < 5.0);
}

#[test]
fn half_cuts_and_hull_and_2d_work_end_to_end() {
    let d = Dir::new("ops");
    let src = r#"part("Cut") difference() { cube(10); translate([0, 0, 4]) rotate([180, 0, 0]) half(); }
part("Kept") translate([20, 0, 0]) intersection() { cube(10); half(frame([0, 0, 3], [0, 0, 0])); }
part("Hull") translate([40, 0, 0]) hull() { cube(2); translate([8, 8, 8]) cube(2); }
part("Plate") translate([60, 0, 0]) linear_extrude(2) difference() { square(10); translate([5, 5]) circle(d=4, $fn=16); offset(delta=-4) square(10); }
part("Ring") translate([80, 0, 0]) rotate_extrude($fn=12) translate([5, 0]) square([1, 2]);
check(abs(volume("Cut") - 400) < 1e-9, "half removes what is above z=4 after the flip");
check(abs(volume("Kept") - 300) < 1e-9, "intersection keeps what is below z=3");
check(volume("Hull") > 16 && volume("Hull") < 1000, "hull");
"#;
    let f = d.write("ops.reopenscad", src);
    let o = run(&["check", &f]);
    assert_eq!((o.code, o.answer().as_str()), (0, "PASS  5 parts, 3 of 3 checks passed"), "{}", o.show());
}

#[test]
fn analysis_functions_answer_checks() {
    let d = Dir::new("analysis");
    // a peg in a hole with 0.25 mm play all round, a plate 3 mm above it
    let f = d.write(
        "peg.reopenscad",
        r#"part("Block") difference() { cube([20, 20, 10]); translate([10, 10, 2]) cylinder(h=20, d=6.5, $fn=64); }
part("Peg") translate([10, 10, 2.5]) cylinder(h=12, d=6, $fn=64);
part("Roof") translate([0, 0, 20]) cube([20, 20, 2]);
check(gap("Peg", "Roof") >= 6, "peg clears the roof");
check(travel("Peg", [0, 0, 30]) >= 10, "peg pulls out");
check(gap("Peg", "Block", move=[0.2, 0, 0]) > 0, "peg has play");
check(thickness("Roof") >= 3, "roof is stiff");
check(overhang("Roof") == 0, "roof prints flat");
check(len(edges("Roof", angle=80)) == 12, "roof has twelve sharp edges");
"#,
    );
    let o = run(&["check", &f]);
    assert_eq!(o.code, 1, "{}", o.show());
    assert_eq!(o.answer(), "FAIL  3 parts, 3 of 6 checks passed", "{}", o.show());
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert!(lines[1].starts_with("  fail  peg clears the roof: gap 5.5 < 6 at [") && lines[1].ends_with("peg.reopenscad:4"), "{}", o.show());
    assert!(lines[2].starts_with("  fail  peg pulls out: travel 5.5 < 10 at [") && lines[2].ends_with("peg.reopenscad:5"), "{}", o.show());
    assert!(lines[3].starts_with("  fail  roof is stiff: thickness 2 < 3 at [") && lines[3].ends_with("peg.reopenscad:7"), "{}", o.show());

    // a part name that does not exist is an error, never a pass or an unknown
    let g = d.write("typo.reopenscad", "part(\"A\") cube(5);\npart(\"B\") translate([9, 0, 0]) cube(5);\ncheck(gap(\"A\", \"C\") > 1, \"apart\");\n");
    let o = run(&["check", &g]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("there is no part \"C\""), "{}", o.show());

    // text and its metrics agree
    let t = d.write("text.reopenscad", "m = textmetrics(\"Hi\", size=10);\npart(\"Label\") linear_extrude(1) text(\"Hi\", size=10);\ncheck(abs(bounds(\"Label\")[1].x - bounds(\"Label\")[0].x - m.size.x) < 0.01, \"metrics match the letters\");\npart(\"Bolt\") translate([30, 0, 0]) thread(d=8, pitch=1.25, h=10);\ncheck(volume(\"Bolt\") > 300, \"bolt is solid\");\n");
    let o = run(&["check", &t]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(o.answer(), "PASS  2 parts, 2 of 2 checks passed", "{}", o.show());
}
