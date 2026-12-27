//! The solve stage around a canned engine: bands, decisions, what is and is not tested, the
//! store, options and JSON. The real engine is tried on the designs of designs/solver-examples.

mod common;
#[path = "common/fake.rs"]
mod canned;
use canned::fake;
use common::*;
use reopenscad::json::Json;

/// An arm 100 mm long on a wall, with these extra statements.
fn arm(extra: &str) -> String {
    arm_of("material=material(\"PETG\", infill=40, walls=3)", "", extra)
}
/// The strength check most of these designs carry.
const SAFE: &str = "check(safety(\"Arm\", setup=\"shelf\") >= $safety, \"\\\"Arm\\\" under \\\"shelf\\\"\");";
/// The arm with that check, after these extra statements.
fn safe(extra: &str) -> String {
    arm(&format!("{extra}\n{SAFE}"))
}
fn arm_of(material: &str, setting: &str, extra: &str) -> String {
    format!(
        "{setting}\npart(\"Wall\", ref=true) translate([-10, -20, -20]) cube([10, 60, 60]);\n\
         part(\"Arm\", print=[90, 0, 0], {material}) cube([100, 20, 10]);\n\
         loads(\"shelf\", lasting=\"sustained\") {{\n\
           fix(\"Arm\", on=\"Wall\");\n\
           force(\"Arm\", [0, 0, -20], in=[[90, 0, 10], [100, 20, 10]]);\n\
         }}\n{extra}\n"
    )
}

#[test]
fn canned_engine() {
    canned::enter();
}

fn json(o: &Out) -> Json {
    Json::parse(o.stdout.trim()).unwrap_or_else(|e| panic!("{e}: {}", o.show()))
}

fn line<'a>(o: &'a Out, what: &str) -> &'a str {
    o.stdout.lines().find(|l| l.contains(what)).unwrap_or_else(|| panic!("no line with `{what}`: {}", o.show()))
}

#[test]
fn a_strength_check_says_what_it_rests_on() {
    let d = Dir::new("solve-auto");
    let f = d.write("a.reopenscad", &safe(""));
    let o = fake(&["check", &f, "--all"], "safety=2.8:0.3");
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(o.answer().split(" (").next().unwrap().split(", 0").next().unwrap(), "PASS  2 parts, 1 of 1 check passed", "{}", o.show());
    let l = line(&o, "under");
    assert!(l.starts_with("  pass  \"Arm\" under \"shelf\": safety 2.8 ± 0.3 >= 2 (estimated, factor 2, sustained, grid 0.5 mm, table values, not calibrated), along layers at [0.0, 0.0, 0.0]   a.reopenscad:9"), "{l}");
    // without --all a pass is silent, but not what it rests on
    let o = fake(&["check", &f], "safety=2.8:0.3");
    assert!(!o.stdout.contains("  pass ") && line(&o, "note").contains("not calibrated"), "{}", o.show());
    let o = fake(&["check", &f], "safety=1.5:0.3");
    assert_eq!(o.code, 1);
    assert!(line(&o, "  fail  ").contains("\"Arm\" under \"shelf\": safety 1.5 ± 0.3 < 2 (estimated, factor 2, sustained"), "{}", o.show());
    // the asked factor follows $safety
    let o = fake(&["check", &f, "-D", "$safety=1.1", "--all"], "safety=1.5:0.3");
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(line(&o, "  pass  ").contains(">= 1.1 (estimated, factor 1.1, sustained"), "{}", o.show());
}

#[test]
fn only_the_written_checks_are_run() {
    let d = Dir::new("solve-named");
    let f = d.write("a.reopenscad", &arm("check(safety(\"Arm\", setup=\"shelf\") >= 1.2, \"strong enough\");"));
    let o = fake(&["check", &f, "--all"], "safety=1.6:0.2");
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(line(&o, "strong enough").contains("safety 1.6 ± 0.2 >= 1.2 (estimated, factor 1.2, sustained, grid 0.5 mm"), "{}", o.show());
    // too weak, and nothing asks
    let o = fake(&["check", &d.write("n.reopenscad", &arm("")), "--all"], "safety=0.6:0.2");
    assert!(o.code == 0 && o.answer().contains("no checks"), "{}", o.show());
    let f = d.write("b.reopenscad", &arm("check(deflection(\"Arm\", setup=\"shelf\") <= 2.5, \"stiff\");"));
    let o = fake(&["check", &f, "--all"], "safety=1.6:0.2");
    assert_eq!(o.code, 0);
    assert!(line(&o, "stiff").contains("deflection 1.60 ± 0.10 <= 2.5 (sustained, grid 0.5 mm"), "{}", o.show());
}

#[test]
fn a_simulation_that_cannot_run_is_an_error_or_makes_its_check_unknown() {
    let d = Dir::new("solve-error");
    let f = d.write("a.reopenscad", &arm("check(volume(\"Arm\") > 1, \"solid\");"));
    let o = fake(&["check", &f], "unknown=out_of_ideas");
    assert!(o.code == 2 && o.answer().starts_with("ERROR  2 parts, 1 of 1 check passed"), "{}", o.show());
    assert!(line(&o, "  error  ").contains("\"shelf\" could not run: out of ideas") && line(&o, "  error  ").ends_with("a.reopenscad:4"), "{}", o.show());
    assert!(o.answer().contains("1 simulation could not run") && o.stdout.lines().last().unwrap() == "ERROR  every check passed, but \"shelf\" could not run; exit code 2", "{}", o.show());
    let j = json(&fake(&["check", &f, "--json"], "unknown=out_of_ideas"));
    assert_eq!(j.get("result").unwrap().as_str(), Some("error"));
    assert_eq!(j.get("errors").unwrap().as_arr().unwrap()[0].get("simulation").unwrap().as_str(), Some("shelf"));
    // a check that reads it says so itself
    let o = fake(&["check", &d.write("b.reopenscad", &safe(""))], "unknown=out_of_ideas");
    assert!(o.code == 1 && line(&o, "  unknown  ").contains("out of ideas") && !o.stdout.contains("  error  "), "{}", o.show());
    // not solved yet is no error
    assert_eq!(fake(&["check", &f, "--no-solve"], "").code, 0);
}

#[test]
fn a_check_is_decided_only_when_both_ends_agree() {
    let d = Dir::new("solve-band");
    // the band reaches over the limit, and stays that wide on the finer grid
    let f = d.write("a.reopenscad", &safe(""));
    let o = fake(&["check", &f], "safety=2.1:0.3");
    assert_eq!(o.code, 1);
    assert!(line(&o, "  unknown  ").contains("\"Arm\" under \"shelf\": too close to call: safety 2.1 ± 0.3 against 2 at grid 0.32 mm"), "{}", o.show());
    assert!(o.stderr.contains("at grid 0.32 mm"), "it tries a finer grid first: {}", o.show());
    // a finer grid settles it, either way
    let o = fake(&["check", &f, "--all"], "safety=2.1:0.3 fine=0.05");
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(line(&o, "under").contains("safety 2.1 ± 0.05 >= 2 (estimated, factor 2, sustained, grid 0.32 mm") || line(&o, "under").contains("safety 2.10 ± 0.05 >= 2"), "{}", o.show());
    assert!(line(&o, "  solve  ").contains("solved again on this finer grid"), "{}", o.show());
    assert_eq!(fake(&["check", &f], "safety=1.9:0.3 fine=0.05").code, 1);
    // a grid the design asks for is the grid it gets
    let o = fake(&["check", &f, "-D", "$grid=0.5"], "safety=2.1:0.3 fine=0.05");
    assert!(line(&o, "  unknown  ").contains("against 2 at grid 0.5 mm") && !o.stderr.contains("0.32"), "{}", o.show());
}

#[test]
fn bands_go_through_any_arithmetic() {
    let d = Dir::new("solve-arith");
    let check = |cond: &str| d.write("a.reopenscad", &arm(&format!("$grid = 0.5;\ncheck({cond}, \"it\");")));
    let status = |cond: &str, spec: &str| -> String {
        let f = check(cond);
        let o = fake(&["check", &f, "--all"], spec);
        line(&o, "  it: ").trim().split(' ').next().unwrap().to_string()
    };
    let spec = "safety=3:0.5 deflection=1:0.2";
    // the middle passes, one end does not
    assert_eq!(status("abs(deflection(\"Arm\", setup=\"shelf\") - 1) <= 0.1", spec), "unknown");
    assert_eq!(status("abs(deflection(\"Arm\", setup=\"shelf\") - 1) <= 0.3", spec), "pass");
    assert_eq!(status("abs(deflection(\"Arm\", setup=\"shelf\") - 2) <= 0.3", spec), "fail");
    // each number at its own end: 3.5 / 0.8 is over 4, 3 / 1 is not
    assert_eq!(status("safety(\"Arm\", setup=\"shelf\") / deflection(\"Arm\", setup=\"shelf\") <= 4", spec), "unknown");
    assert_eq!(status("safety(\"Arm\", setup=\"shelf\") >= 2 && deflection(\"Arm\", setup=\"shelf\") <= 1.5", spec), "pass");
    // the other side of `&&` decides alone
    assert_eq!(status("safety(\"Arm\", setup=\"shelf\") >= 3 && volume(\"Arm\") < 1", spec), "fail");
    // a vector: its length counts, not only its corners
    assert_eq!(status("norm(displacement(\"Arm\", at=[100, 10, 10], setup=\"shelf\")) <= 1.05", spec), "unknown");
    assert_eq!(status("norm(displacement(\"Arm\", at=[100, 10, 10], setup=\"shelf\")) <= 1.5", spec), "pass");
    // without a comparison the readings are named
    let f = check("safety(\"Arm\", setup=\"shelf\") >= 3 ? true : false");
    let o = fake(&["check", &f], spec);
    assert!(line(&o, "  it: ").contains("too close to call: safety 3.0 ± 0.5 at grid 0.5 mm"), "{}", o.show());
}

#[test]
fn a_second_run_reads_the_stored_result_and_a_change_solves_again() {
    let d = Dir::new("solve-store");
    let f = d.write("a.reopenscad", &safe(""));
    let spec = "safety=3:0.3 sleep=0.3";
    let cached = |o: &Out| json(o).get("solves").unwrap().as_arr().unwrap()[0].get("cached").unwrap().as_bool().unwrap();
    let first = fake(&["check", &f, "--json"], spec);
    assert!(!cached(&first), "{}", first.show());
    assert!(first.stderr.contains("solve  loads \"shelf\":") && first.stderr.contains("at grid 0.5 mm, about"), "{}", first.show());
    let second = fake(&["check", &f, "--json"], spec);
    assert!(cached(&second) && !second.stderr.contains("solve  "), "{}", second.show());
    let checks = |o: &Out| stable(&format!("{}", json(o).get("checks").unwrap()));
    assert_eq!(checks(&first), checks(&second), "a stored result gives the same answer");
    assert_eq!(json_num(&second.stdout, "solve"), Some(0.0));
    // a comment, another check or another colour does not solve again
    d.write("a.reopenscad", &format!("// moved down a line\n{}", arm("check(volume(\"Arm\") > 1, \"solid\");")));
    assert!(cached(&fake(&["check", &f, "--json"], spec)));
    // the load, the material, the duration, the shape and the print pose do
    let was = safe("");
    for (from, to) in [("-20]", "-21]"), ("walls=3", "walls=4"), ("sustained", "short"), ("[100, 20, 10])", "[101, 20, 10])"), ("[90, 0, 0]", "[0, 0, 0]")] {
        assert!(was.contains(from));
        d.write("a.reopenscad", &was.replace(from, to));
        let o = fake(&["check", &f, "--json"], spec);
        assert!(!cached(&o), "{from} -> {to}: {}", o.show());
    }
    // without the directory nothing is kept
    d.write("a.reopenscad", &was);
    assert!(!cached(&fake(&["check", &f, "--json", "--no-cache"], spec)));
    // another engine never reads these files
    assert!(!cached(&fake(&["check", &f, "--json"], "safety=3.1:0.3")));
}

#[test]
fn no_solve_and_the_limit_leave_the_rest_of_the_report_alone() {
    let d = Dir::new("solve-off");
    let f = d.write("a.reopenscad", &safe("check(volume(\"Arm\") > 1, \"solid\");"));
    let o = fake(&["check", &f, "--no-solve", "--all"], "safety=3:0.3");
    assert_eq!(o.code, 1);
    assert!(line(&o, "under").starts_with("  unknown  \"Arm\" under \"shelf\": not solved") && line(&o, "solid").starts_with("  pass"), "{}", o.show());
    assert!(!o.stderr.contains("solve  "));
    let o = fake(&["check", &f, "--solve-limit", "0.2", "--all"], "safety=3:0.3 sleep=30");
    assert_eq!(o.code, 1);
    assert!(line(&o, "under").contains("solve stopped after 0.2 s (--solve-limit)") && line(&o, "solid").starts_with("  pass"), "{}", o.show());
    // a stop is not a result: with time it is solved
    assert_eq!(fake(&["check", &f], "safety=3:0.3").code, 0);
    // and once stored, --no-solve has it
    assert_eq!(fake(&["check", &f, "--no-solve"], "safety=3:0.3").code, 0);
    // the whole command still stops at --timeout
    let o = fake(&["check", &f, "--timeout", "0.3"], "safety=3:0.3 sleep=31");
    assert!(o.code == 2 && o.stdout.contains("timed out"), "{}", o.show());
    assert_eq!(fake(&["check", &f, "--solve-limit", "0"], "").code, 3);
}

#[test]
fn unknown_says_what_to_add() {
    let d = Dir::new("solve-unknown");
    let reason = |material: &str, setting: &str, spec: &str| -> String {
        let f = d.write("a.reopenscad", &arm_of(material, setting, SAFE));
        let o = fake(&["check", &f], spec);
        assert_eq!(o.code, 1, "{}", o.show());
        line(&o, "  unknown  ").to_string()
    };
    assert!(reason("ref=false", "", "").contains("part \"Arm\" has no material"));
    assert!(reason("material=material(\"PETG\")", "", "").contains("material of \"Arm\" is printed and has no infill= / walls="));
    assert!(reason("material=material(\"PETG\", infill=40)", "", "").contains("material of \"Arm\" is printed and has no walls="));
    assert!(reason("ref=false", "$material = material(\"PETG\", walls=2);", "").contains("has no infill="));
    assert!(reason("material=material(\"AL6061-T6\")", "", "unknown=not_converged:_residual_3e-3").contains("not converged: residual 3e-3"));
    // a split part
    let f = d.write("s.reopenscad", &safe("split(\"Arm\", at=frame([50, 0, 0], [0, 90, 0]), pins=0);"));
    let o = fake(&["check", &f], "");
    assert!(line(&o, "  unknown  ").contains("\"Arm\" is split: not supported yet"), "{}", o.show());
}

#[test]
fn a_selection_without_a_surface_stops_the_build_at_its_line() {
    let d = Dir::new("solve-select");
    let base = safe("");
    let error = |from: &str, to: &str| -> String {
        assert!(base.contains(from), "{from}");
        let f = d.write("a.reopenscad", &base.replace(from, to));
        let o = fake(&["check", &f], "");
        assert_eq!(o.code, 2, "{}", o.show());
        line(&o, "  error  ").to_string()
    };
    let e = error("in=[[90, 0, 10], [100, 20, 10]]", "in=[[90, 0, 12], [100, 20, 14]]");
    assert!(e.contains("force() selects no surface: \"Arm\" has none in the box [90.0, 0.0, 12.0] to [100.0, 20.0, 14.0]") && e.contains("a.reopenscad:6"), "{e}");
    let e = error("cube([100, 20, 10])", "translate([1, 0, 0]) cube([99, 20, 10])");
    assert!(e.contains("fix() selects no surface: \"Arm\" does not touch \"Wall\"") && e.contains("a.reopenscad:5"), "{e}");
    let e = error("fix(\"Arm\", on=\"Wall\")", "screw(\"Arm\", at=frame([50, 10, 10], [180, 0, 0]), head=8, d=4)");
    assert!(e.contains("screw() finds no face of \"Arm\" under the head at [50.0, 10.0, 10.0]") && e.contains("+Z pointing out"), "{e}");
    let e = error("fix(\"Arm\", on=\"Wall\")", "fix(\"Arm\", at=[50, 10, 30], d=8)");
    assert!(e.contains("has none within 4 mm of [50.0, 10.0, 30.0]"), "{e}");
}

/// A name that is wrong in a later expression is found before anything is solved, and an
/// expression that fails while it is worked out leaves the answers of the others.
#[test]
fn one_bad_expression_does_not_cost_the_others() {
    let d = Dir::new("solve-measure");
    let f = d.write("a.reopenscad", &safe(""));
    let o = fake(&["measure", &f, "safety(\"Arm\", setup=\"shelf\")", "safety(\"Arm\", setup=\"shelv\")"], "");
    assert!(o.code == 2 && o.stdout.contains("there is no loads(\"shelv\")") && o.stdout.contains("nothing was solved") && !o.stderr.contains("solve  "), "{}", o.show());
    let o = fake(&["measure", &f, "volume(\"Arm\")", "volumes(\"Arm\")", "--no-solve"], "");
    assert!(o.code == 2 && o.stdout.contains("volume(\"Arm\") = 20000") && o.stdout.contains("unknown function `volumes`"), "{}", o.show());
    let o = fake(&["measure", &f, "volume(\"Arm\")", "volumes(\"Arm\")", "--no-solve", "--json"], "");
    assert!(o.code == 2 && o.stdout.contains("\"value\":20000") && o.stdout.contains("\"error\":\"unknown function") && json_str(&o.stdout, "result").as_deref() == Some("error"), "{}", o.show());
}

#[test]
fn a_face_inside_the_solid_is_said_to_be_buried() {
    let d = Dir::new("solve-buried");
    let f = d.write("a.reopenscad", &safe("").replace("in=[[90, 0, 10], [100, 20, 10]]", "in=[[90, 5, 4], [95, 15, 6]]"));
    let o = fake(&["check", &f], "");
    assert!(o.code == 2 && line(&o, "  error  ").contains("that place is inside the solid, under its surface"), "{}", o.show());
}

#[test]
fn wrong_questions_are_errors_that_say_what_exists() {
    let d = Dir::new("solve-wrong");
    let f = d.write("a.reopenscad", &arm("state(\"open\") move(\"Arm\", [0, 0, 5]);"));
    let ask = |e: &str| {
        let o = fake(&["measure", &f, e], "");
        assert_eq!(o.code, 2, "{e}: {}", o.show());
        line(&o, "  error  ").to_string()
    };
    assert!(ask("safety(\"Arm\", setup=\"shelv\")").contains("there is no loads(\"shelv\"); did you mean `shelf`?") || ask("safety(\"Arm\", setup=\"shelv\")").contains("shelf"));
    assert!(ask("safety(\"Wall\", setup=\"shelf\")").contains("loads \"shelf\" loads \"Arm\", not \"Wall\""));
    assert!(ask("safety(\"Amr\", setup=\"shelf\")").contains("there is no part \"Amr\""));
    assert!(ask("displacement(\"Arm\", at=[50, 10, 40], setup=\"shelf\")").contains("is not on the surface of \"Arm\", which is 30"));
    assert!(ask("deflection(\"Arm\", setup=\"shelf\", in=[[0, 0, 20], [1, 1, 30]])").contains("has no surface in that box"));
    let o = fake(&["measure", &f, "safety(\"Arm\", setup=\"shelf\")", "--state", "open"], "");
    assert!(o.code == 2 && o.stdout.contains("belongs to state \"assembled\""), "{}", o.show());
    let bare = d.write("b.reopenscad", "part(\"Arm\") cube(10);");
    let o = fake(&["measure", &bare, "safety(\"Arm\", setup=\"shelf\")"], "");
    assert!(o.code == 2 && o.stdout.contains("the design has no loads() block") && o.stdout.contains("guide loads"), "{}", o.show());
}

#[test]
fn a_setup_brings_its_own_state() {
    let d = Dir::new("solve-state");
    let text = safe("state(\"open\") { move(\"Arm\", [0, 0, 5]); }\ncheck(deflection(\"Arm\", setup=\"shelf\") <= 5, \"stiff\");").replace("lasting=\"sustained\"", "lasting=\"sustained\", state=\"open\"").replace("[90, 0, 10], [100, 20, 10]", "[90, 0, 15], [100, 20, 15]");
    let f = d.write("a.reopenscad", &text);
    let o = fake(&["check", &f, "--all"], "");
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(line(&o, "stiff").contains("in state \"open\"") && line(&o, "under").contains("in state \"open\""), "{}", o.show());
    // the build direction and the points move with the state
    let o = fake(&["measure", &f, "displacement(\"Arm\", at=[100, 10, 15], setup=\"shelf\")"], "deflection=2:0.1");
    assert!(o.stdout.contains("-2.0"), "{}", o.show());
}

#[test]
fn measure_shows_estimates_with_their_band() {
    let d = Dir::new("solve-measure");
    let f = d.write("a.reopenscad", &safe(""));
    let o = fake(&["measure", &f, "deflection(\"Arm\", setup=\"shelf\")", "reaction(\"Arm\", setup=\"shelf\")", "deflection(\"Arm\", setup=\"shelf\", in=[[49, 0, 10], [51, 20, 10]])", "deflection(\"Arm\", setup=\"shelf\", along=[0, 0, -1])"], "deflection=2:0.1");
    assert_eq!(o.code, 0, "{}", o.show());
    let l: Vec<&str> = o.stdout.lines().collect();
    assert!(l[0].contains(" = 2.0 ± 0.1 at ") || l[0].contains(" = 2.00 ± 0.10 at"), "{}", o.show());
    assert!(l[1].contains("20.00 ± 0.10]"), "{}", o.show());
    assert!(l[2].contains(" = 1.02 ± ") , "half way out: {}", o.show());
    assert!(l[3].contains(" = 2.0"), "{}", o.show());
    assert!(line(&o, "  solve  ").contains("loads \"shelf\" on \"Arm\": sustained, grid 0.5 mm"), "{}", o.show());
    let j = json(&fake(&["measure", &f, "deflection(\"Arm\", setup=\"shelf\")", "--json"], "deflection=2:0.1"));
    let v = &j.get("values").unwrap().as_arr().unwrap()[0];
    assert_eq!((v.get("low").unwrap().as_f64(), v.get("high").unwrap().as_f64()), (Some(1.9), Some(2.1)));
    // a measurement file reads the same numbers
    d.write("a.measure.reopenscad", "row(\"arm\", safety=safety(\"Arm\", setup=\"shelf\"), sag=deflection(\"Arm\", setup=\"shelf\"));");
    let o = fake(&["measure", &f], "deflection=2:0.1");
    assert!(o.code == 0 && o.stdout.contains("3.0 ± 0.3"), "{}", o.show());
}

#[test]
fn mass_counts_the_shell_and_the_infill_and_needs_no_solve() {
    let d = Dir::new("solve-mass");
    let f = d.write(
        "m.reopenscad",
        "part(\"Solid\", material=material(\"PETG\", infill=100, walls=3)) cube([40, 30, 20]);\n\
         part(\"Light\", material=material(\"PETG\", infill=20, walls=3)) translate([50, 0, 0]) cube([40, 30, 20]);\n\
         part(\"Metal\", material=material(\"AL6061-T6\")) translate([100, 0, 0]) cube(10);\npart(\"None\") translate([150, 0, 0]) cube(10);\n",
    );
    let o = run(&["measure", &f, "mass(\"Solid\")", "mass(\"Light\")", "mass(\"Metal\")", "mass(\"None\")", "--json"]);
    let v: Vec<Option<f64>> = json(&o).get("values").unwrap().as_arr().unwrap().iter().map(|v| v.get("value").unwrap().as_f64()).collect();
    assert!((v[0].unwrap() - 24.0 * 1.27).abs() < 1e-9 && (v[2].unwrap() - 2.7).abs() < 1e-9, "{v:?}");
    let core = (40.0 - 2.52) * (30.0 - 2.52) * (20.0 - 1.6) / 24000.0;
    assert!((v[1].unwrap() - 24.0 * 1.27 * (1.0 - 0.8 * core)).abs() < 0.2, "{v:?}");
    assert!(v[3].is_none() && o.stdout.contains("part \\\"None\\\" has no material"), "{}", o.show());
}

#[test]
fn json_has_the_setup_the_solve_and_the_numbers_of_each_check() {
    let d = Dir::new("solve-json");
    let f = d.write("a.reopenscad", &safe("check(volume(\"Arm\") > 1, \"solid\");"));
    let j = json(&fake(&["check", &f, "--json"], "safety=2.8:0.3"));
    let one = |k: &str| j.get(k).unwrap().as_arr().unwrap()[0].clone();
    let s = one("solves");
    for (k, v) in [("name", "shelf"), ("kind", "structure"), ("part", "Arm"), ("status", "solved"), ("lasting", "sustained"), ("mode", "along layers")] {
        assert_eq!(s.get(k).and_then(|x| x.as_str()), Some(v), "{k} in {s}");
    }
    for k in ["grid", "cells", "solve_seconds", "iterations", "memory"] {
        assert!(s.get(k).and_then(|x| x.as_f64()).is_some(), "{k} in {s}");
    }
    assert_eq!(*s.get("reason").unwrap(), Json::Null);
    let l = one("loads");
    assert_eq!(l.get("supports").unwrap().as_arr().unwrap()[0].get("on").unwrap().as_str(), Some("Wall"));
    assert_eq!(format!("{}", l.get("loads").unwrap().as_arr().unwrap()[0].get("force").unwrap()), "[0,0,-20]");
    let checks = j.get("checks").unwrap().as_arr().unwrap();
    assert_eq!((checks[0].get("automatic").is_none(), checks[0].get("value").unwrap()), (true, &Json::Null));
    let c = &checks[1];
    for (k, v) in [("value", 2.8), ("band", 0.3), ("low", 2.5), ("factor", 2.0), ("grid", 0.5), ("margin", 0.8)] {
        assert!((c.get(k).unwrap().as_f64().unwrap() - v).abs() < 1e-9, "{k} in {c}");
    }
    assert_eq!((c.get("lasting").unwrap().as_str(), c.get("mode").unwrap().as_str(), c.get("calibrated").unwrap().as_bool()), (Some("sustained"), Some("along layers"), Some(false)));
    // `info` shows the setup and every number of the material
    let o = run(&["info", &f]);
    assert!(line(&o, "shelf").contains("sustained on \"Arm\": fix on \"Wall\", force 20 N") && line(&o, "E 1500 MPa").contains("(table values)"), "{}", o.show());
    let i = json(&run(&["info", &f, "--json"]));
    assert_eq!(format!("{}", i.get("loads").unwrap()), format!("{}", j.get("loads").unwrap()));
}

#[test]
fn a_grid_sweep_solves_one_at_a_time_and_shows_the_values() {
    let d = Dir::new("solve-sweep");
    let f = d.write("a.reopenscad", &safe(""));
    let o = fake(&["check", &f, "-D", "$grid=1:-0.25:0.5"], "safety=3:0.3 sleep=0.2");
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.lines().nth(1).unwrap().contains("solve s"), "{}", o.show());
    assert!(o.stdout.contains("solved values; columns are $grid") && o.stdout.matches("3.0 ± 0.3").count() == 3, "{}", o.show());
    // each solve starts only after the one before has ended
    let steps: Vec<bool> = o.stderr.lines().filter(|l| l.starts_with("solve  ")).map(|l| l.contains("solved in")).collect();
    assert_eq!(steps, [false, true, false, true, false, true], "{}", o.show());
}

#[test]
fn too_much_memory_is_refused_before_it_starts() {
    let d = Dir::new("solve-big");
    let f = d.write("a.reopenscad", &safe(""));
    let o = fake(&["check", &f, "-D", "$grid=0.12"], "");
    assert!(o.code == 2 && line(&o, "  error  ").contains("--big"), "{}", o.show());
    assert_eq!(fake(&["check", &f, "-D", "$grid=0.12", "--big"], "").code, 0);
}

#[test]
fn the_real_engine_bends_a_bar_as_beam_theory_says() {
    // coarse on purpose: this is about the way through the tool, the engine has its own tests
    let d = Dir::new("solve-real");
    let f = d.write(
        "bar.reopenscad",
        "$grid = 1;\n$material = material(\"Resin\", E=2200, nu=0.38, S=45, density=1.15);\npart(\"Bar\") translate([0, -6, 0]) cube([80, 12, 8]);\n\
         loads(\"end\", lasting=\"short\") { fix(\"Bar\", in=[[0, -6, 0], [0, 6, 8]]); force(\"Bar\", [0, 0, -4], in=[[80, -6, 0], [80, 6, 8]]); }\n",
    );
    let o = run(&["measure", &f, "deflection(\"Bar\", setup=\"end\")", "reaction(\"Bar\", setup=\"end\").z", "deflection(\"Bar\", setup=\"end\", along=[0, 0, 1])", "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let v: Vec<f64> = json(&o).get("values").unwrap().as_arr().unwrap().iter().map(|v| v.get("value").unwrap().as_f64().unwrap()).collect();
    let sag = 4.0 * 80f64.powi(3) / (3.0 * 2200.0 * 12.0 * 512.0 / 12.0);
    assert!((v[0] - sag).abs() < 0.06 * sag, "{} against {sag}", v[0]);
    assert!((v[1] - 4.0).abs() < 1e-3 && (v[2] + v[0]).abs() < 0.02 * sag, "{v:?}");
}

#[test]
fn the_example_designs_pass_on_a_coarse_grid() {
    // copied: a test leaves no `.cache` next to the designs
    let d = Dir::new("solve-examples");
    let arm = d.write("wall-arm.reopenscad", include_str!("../../../designs/solver-examples/wall-arm.reopenscad"));
    let o = run(&["check", &arm, "-D", "$grid=2", "--all"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(line(&o, "holds twice").contains("safety"), "{}", o.show());
    // two screws and the wall behind them carry the load, no more and no less
    let o = run(&["measure", &arm, "-D", "$grid=2", "reaction(\"Arm\", setup=\"shelf\").z", "--json"]);
    let z = json(&o).get("values").unwrap().as_arr().unwrap()[0].get("value").unwrap().as_f64().unwrap();
    assert!((z - 19.6133).abs() < 0.01, "{z}: {}", o.show());
    let bar = d.write("cantilever.reopenscad", include_str!("../../../designs/solver-examples/cantilever.reopenscad"));
    let o = run(&["check", &bar, "-D", "$grid=1", "--all"]);
    assert_eq!(o.code, 0, "{}", o.show());
    // maximum bending, maximum stress, maximum movement; a pressure and a torque
    let f = d.write("sensor-arm.reopenscad", include_str!("../../../designs/solver-examples/sensor-arm.reopenscad"));
    let o = run(&["check", &f, "-D", "$grid=1", "--all"]);
    assert!(o.code == 0 && ["bend 0.", "stress ", "deflection 0."].iter().all(|t| o.stdout.contains(t)), "{}", o.show());
    let f = d.write("pressure-cap.reopenscad", include_str!("../../../designs/solver-examples/pressure-cap.reopenscad"));
    let o = run(&["check", &f, "-D", "$grid=1", "--all"]);
    assert_eq!(o.code, 0, "{}", o.show());
}

#[test]
fn bend_reads_an_angle_and_stress_a_peak() {
    let d = Dir::new("solve-bend");
    let f = d.write("a.reopenscad", &arm("$grid = 0.5;"));
    let ask = |e: &str| fake(&["measure", &f, e], "deflection=1.6:0 stress=20");
    let value = |e: &str| -> f64 {
        let o = fake(&["measure", &f, e, "--json"], "deflection=1.6:0 stress=20");
        json(&o).get("values").unwrap().as_arr().unwrap()[0].get("value").unwrap().as_f64().unwrap_or_else(|| panic!("{}", o.show()))
    };
    // the fake arm turns as one: 1.6 mm over 100 mm
    let tip = "in=[[90, 0, 10], [100, 20, 10]]";
    let turn = (1.6f64 / 100.0).to_degrees();
    assert!((value(&format!("bend(\"Arm\", setup=\"shelf\", {tip})")) - turn).abs() < 1e-3);
    assert!(value(&format!("bend(\"Arm\", setup=\"shelf\", {tip}, from=[[10, 0, 10], [30, 20, 10]])")) < 1e-3, "it is straight");
    assert!(ask(&format!("bend(\"Arm\", setup=\"shelf\", {tip})")).stdout.contains("= 0.92 ± 0.06 at ["), "{}", ask(&format!("bend(\"Arm\", setup=\"shelf\", {tip})")).show());
    for (e, why) in [
        ("bend(\"Arm\", setup=\"shelf\", in=[[90, 0, 12], [100, 20, 13]])", "has no surface in the box in="),
        ("bend(\"Arm\", setup=\"shelf\", in=5)", "`in` must be a box"),
        ("bend(\"Arm\", setup=\"shelf\")", "needs `in`"),
        ("stress(\"Arm\", setup=\"shelf\", at=[50, 10, 5])", "is not on the surface of \"Arm\", which is 5.0 mm away"),
        ("stress(\"Arm\", setup=\"shelf\", at=[50, 10, 10], in=[[0, 0, 0], [1, 1, 1]])", "not both"),
    ] {
        let o = ask(e);
        assert!(o.code == 2 && o.stdout.contains(why), "{e}: {}", o.show());
    }
    // largest outside the mount, in a box, at a point
    let top = value("stress(\"Arm\", setup=\"shelf\")");
    assert!(top > 19.0 && top < 19.7, "{top}");
    assert!((value("stress(\"Arm\", setup=\"shelf\", in=[[50, 0, 10], [100, 20, 10]])") - 10.0).abs() < 0.2);
    assert!((value("stress(\"Arm\", setup=\"shelf\", at=[75, 10, 10])") - 5.0).abs() < 0.3);
    let o = ask("stress(\"Arm\", setup=\"shelf\", in=[[0, 0, 0], [1, 20, 10]])");
    assert!(o.code == 1 && o.stdout.contains("too close to a support"), "{}", o.show());
    // in a check: labelled as an estimate, decided by its band
    let check = |limit: &str| {
        let f = d.write("c.reopenscad", &arm(&format!("$grid = 0.5;\ncheck(stress(\"Arm\", setup=\"shelf\") <= {limit}, \"stress\");\ncheck(bend(\"Arm\", setup=\"shelf\", {tip}) <= 1, \"straight\");")));
        fake(&["check", &f, "--all"], "deflection=1.6:0 stress=20")
    };
    let o = check("30");
    assert!(o.code == 0 && line(&o, "  stress: ").contains("<= 30 (estimated, sustained, grid 0.5 mm, table values, not calibrated) at [2."), "{}", o.show());
    assert!(line(&o, "straight").contains("bend 0.92 ± 0.06 <= 1 (sustained"), "{}", o.show());
    assert!(line(&check("20"), "  stress: ").trim().starts_with("unknown  stress: too close to call: stress 20 ± 3 against 20"), "{}", check("20").show());
}

#[test]
fn pressure_and_torque_reach_the_engine() {
    let d = Dir::new("solve-pressure");
    // by hand: 0.02 MPa on 100 x 20 mm is 40 N, all of it carried by the wall
    let f = d.write(
        "p.reopenscad",
        "$grid = 1;\n$material = material(\"Resin\", E=2200, nu=0.38, S=45, density=1.15);\npart(\"Bar\") cube([100, 20, 10]);\n\
         loads(\"wind\", lasting=\"short\") { fix(\"Bar\", in=[[0, 0, 0], [0, 20, 10]]); pressure(\"Bar\", 0.02, in=[[0, 0, 10], [100, 20, 10]]); }\n\
         loads(\"twist\", lasting=\"short\") { fix(\"Bar\", in=[[0, 0, 0], [0, 20, 10]]); torque(\"Bar\", [2000, 0, 0], in=[[100, 0, 0], [100, 20, 10]]); }\n",
    );
    let end = "in=[[100, 0, 0], [100, 20, 10]]";
    let o = run(&["measure", &f, "reaction(\"Bar\", setup=\"wind\").z", &format!("bend(\"Bar\", setup=\"wind\", {end})"), &format!("bend(\"Bar\", setup=\"twist\", {end})"), "norm(reaction(\"Bar\", setup=\"twist\"))", "stress(\"Bar\", setup=\"wind\", at=[50, 10, 10])", "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let v: Vec<f64> = json(&o).get("values").unwrap().as_arr().unwrap().iter().map(|v| v.get("value").unwrap().as_f64().unwrap()).collect();
    let near = |got: f64, want: f64, off: f64| assert!((got - want).abs() < off * want, "{got} against {want}: {v:?}");
    near(v[0], 40.0, 1e-3);
    // end slope of a cantilever under an even load q L^3 / (6 E I), I = 20 * 10^3 / 12
    near(v[1], (0.4 * 1e6 / (6.0 * 2200.0 * 20_000.0 / 12.0f64)).to_degrees(), 0.06);
    // twist T L / (G c a b^3), c = 0.229 for a / b = 2
    near(v[2], (2000.0 * 100.0 / (2200.0 / 2.76 * 0.229 * 20.0 * 1000.0f64)).to_degrees(), 0.06);
    assert!(v[3] < 1e-3, "a torque pushes nowhere: {v:?}");
    // half way out: M = q (L/2)^2 / 2, stress = 6 M / (b h^2)
    near(v[4], 6.0 * (0.4 * 2500.0 / 2.0) / (20.0 * 100.0), 0.12);
    // and the files say what they were given
    let o = run(&["info", &f]);
    assert!(o.stdout.contains("fix, pressure 0.02 MPa") && o.stdout.contains("fix, torque 2000 N mm"), "{}", o.show());
}

#[test]
fn a_field_colours_the_part_in_its_own_coordinates() {
    use reopenscad::session::{RunOptions, Session};
    use reopenscad::solving::{field, FieldKind, SolveOptions};
    let d = Dir::new("solve-field");
    // solved 5 mm higher and turned about Z; the field comes back to where the part was drawn
    let text = "$grid = 2;\n$material = material(\"Resin\", E=2200, nu=0.38, S=45, density=1.15);\npart(\"Bar\") cube([80, 12, 8]);\nstate(\"up\") move(\"Bar\", [0, 0, 5], around=frame([0, 0, 0]), angle=90);\n\
                loads(\"end\", lasting=\"short\", state=\"up\") { fix(\"Bar\", in=[[-12, 0, 5], [0, 0, 13]]); force(\"Bar\", [0, 0, -4], in=[[-12, 80, 5], [0, 80, 13]]); }\n";
    let f = d.write("f.reopenscad", text);
    let run = Session::open(&f, true, None).run(&RunOptions { solve: SolveOptions::on(), ..Default::default() }).unwrap_or_else(|e| panic!("{}", e.message));
    let m = field(&run, "end", "Bar", FieldKind::Movement).unwrap();
    assert_eq!((m.unit, m.values.len(), m.moves.len()), ("mm", m.mesh.verts.len(), m.mesh.verts.len()));
    assert!(m.mesh.validate().is_ok() && (m.mesh.volume() - 7680.0).abs() < 1e-3 && m.mesh.verts.len() > 5000);
    let (lo, hi) = m.mesh.bounds().unwrap();
    assert!(lo.iter().all(|x| x.abs() < 1e-9) && (hi[0] - 80.0).abs() < 1e-9, "{lo:?} {hi:?}");
    let tip = (0..m.values.len()).max_by(|a, b| m.values[*a].total_cmp(&m.values[*b])).unwrap();
    assert!((m.mesh.verts[tip][0] - 80.0).abs() < 1e-6 && m.moves[tip][2] < -0.3 && m.moves[tip][2].abs() <= m.values[tip]);
    assert!((m.range.1 as f64 - m.band.value).abs() < 0.02 * m.band.value && m.band.low < m.band.value, "{:?} {:?}", m.range, m.band);
    let s = field(&run, "end", "Bar", FieldKind::Stress).unwrap();
    let u = field(&run, "end", "Bar", FieldKind::Usage).unwrap();
    assert!(s.values.iter().any(|x| x.is_nan()) && s.range.1 > 1.0 && s.unit == "MPa", "the mount is left out");
    assert!((u.band.value * 45.0 - s.band.value).abs() < 0.1 * s.band.value, "usage is stress over strength: {:?} {:?}", u.band, s.band);
    assert!(u.marks.len() == 1 && u.marks[0].at[0] < 40.0 && u.note.starts_with("estimated, short, grid 2 mm"), "{:?} {}", u.marks, u.note);
    assert!(field(&run, "end", "Baz", FieldKind::Usage).is_none() && field(&run, "other", "Bar", FieldKind::Usage).is_none());
    // the stored result has the field too; nothing is solved for it
    let again = Session::open(&f, true, None).run(&RunOptions::default()).unwrap_or_else(|e| panic!("{}", e.message));
    assert_eq!(field(&again, "end", "Bar", FieldKind::Movement).unwrap().values, m.values);
}

#[test]
fn a_rendered_field_bends_ten_times_unless_told_otherwise() {
    let d = Dir::new("solve-render");
    let f = d.write("arm.reopenscad", &include_str!("../../../designs/solver-examples/sensor-arm.reopenscad").replace("loads(\"camera\"", "$grid = 2;\nloads(\"camera\""));
    let o = run(&["check", &f]);
    assert_eq!(o.code, 0, "{}", o.show());
    let picture = |name: &str, more: &[&str]| {
        let out = d.0.join(name);
        let o = run(&[&["render", f.as_str(), "--field", "strength", "--setup", "camera", "--size", "500x400", "-o", out.to_str().unwrap()], more].concat());
        assert_eq!(o.code, 0, "{}", o.show());
        std::fs::read(out).unwrap()
    };
    let plain = picture("a.png", &[]);
    assert!(plain == picture("b.png", &["--exaggerate", "10"]), "ten times by default");
    assert!(plain != picture("c.png", &["--exaggerate", "0"]));
}
