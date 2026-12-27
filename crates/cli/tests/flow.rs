//! `flow()` setups around a canned airflow engine: bands, guards, the automatic heat test, the
//! store, options and JSON. The real engine is tried on the designs of designs/solver-examples.

mod common;
#[path = "common/fake.rs"]
mod canned;
use canned::fake;
use common::*;
use reopenscad::json::Json;

#[test]
fn canned_engine() {
    canned::enter();
}

/// A case with a hot chip and a fan, with these extra statements.
fn case(body: &str, extra: &str) -> String {
    format!(
        "part(\"Case\") difference() {{ cube([60, 40, 40]); translate([-1, 4, 4]) cube([62, 32, 32]); }}\n\
         part(\"Chip\", material=material(\"AL6061-T6\", max_temp=80)) translate([25, 15, 10]) cube([12, 12, 12]);\n\
         flow(\"cooling\", ambient=20, grid=2) {{\n\
           fan(\"fan\", at=frame([-10, 20, 20], [0, 90, 0]), d=30, free=12, pressure=30);\n\
           gate(\"slot\", at=frame([59, 20, 20], [0, 90, 0]), size=[20, 20]);\n\
           probe(\"exit\", at=[50, 20, 30]);\n\
           {body}\n\
         }}\n{extra}\n"
    )
}
const HEAT: &str = "heat(\"Chip\", watts=3);";

fn json(o: &Out) -> Json {
    Json::parse(o.stdout.trim()).unwrap_or_else(|e| panic!("{e}: {}", o.show()))
}
fn line<'a>(o: &'a Out, what: &str) -> &'a str {
    o.stdout.lines().find(|l| l.contains(what)).unwrap_or_else(|| panic!("no line with `{what}`: {}", o.show()))
}
/// The word and the text of the one check of `text`.
fn verdict(d: &Dir, text: &str, spec: &str) -> (String, String) {
    let f = d.write("v.reopenscad", text);
    let o = fake(&["check", &f, "--all"], spec);
    let l = line(&o, "  it").trim().to_string();
    (l.split(' ').next().unwrap().to_string(), l)
}
fn one(d: &Dir, cond: &str, body: &str, spec: &str) -> (String, String) {
    verdict(d, &case(body, &format!("check({cond}, \"it\");")), spec)
}

#[test]
fn a_check_is_decided_only_when_the_whole_band_agrees() {
    let d = Dir::new("flow-band");
    let rate = |least: f64, spec: &str| one(&d, &format!("flow_rate(\"slot\", setup=\"cooling\") >= {least}"), "", spec);
    // turbulent: 30 %
    let (w, l) = rate(6.5, "rate=10 air=turbulent");
    assert!(w == "pass" && l.contains("flow_rate 10 ± 3") && l.contains("(estimated, turbulent, grid 2 mm)"), "{l}");
    let (w, l) = rate(8.0, "rate=10 air=turbulent");
    assert!(w == "unknown" && l.contains("too close to call") && l.contains("leave more room"), "{l}");
    assert_eq!(rate(14.0, "rate=10 air=turbulent").0, "fail");
    // the fan of a narrow passage or squeezed air is only a rough estimate
    let (w, l) = rate(6.5, "rate=10 air=turbulent passage=6");
    assert!(w == "unknown" && l.contains("rough estimate"), "{l}");
    assert_eq!(rate(6.5, "rate=10 air=turbulent squeeze=0.05").0, "unknown");
}

#[test]
fn what_the_solver_cannot_know_is_unknown_and_says_what_to_change() {
    let d = Dir::new("flow-unknown");
    let q = "flow_rate(\"slot\", setup=\"cooling\") >= 1";
    for (spec, why) in [
        ("rate=10 squeeze=0.2", "squeezed the air by 20 %"),
        ("rate=10 passage=3", "a gap only 3 cells wide"),
        ("rate=14", "faster than it can blow freely"),
        ("rate=-3", "backwards through fan"),
        ("rate=10 unsettled=slot", "not settled"),
        ("air_unknown=it_broke", "it broke"),
    ] {
        let (w, l) = one(&d, q, "", spec);
        assert!(w == "unknown" && l.contains(why), "{spec}: {l}");
    }
    // a condition the reading cannot change is not harmed by it, an unsettled one is not a pass
    let (w, _) = one(&d, "flow_rate(\"slot\", setup=\"cooling\") < 100 || true", "", "rate=10 unsettled=slot");
    assert_ne!(w, "fail");
}

#[test]
fn pressures_that_are_nearly_equal_keep_the_doubt_of_each() {
    let d = Dir::new("flow-drop");
    // 20 - 19 = 1, but each is known to 30 % only
    let (w, l) = one(&d, "pressure_drop(\"fan\", \"slot\", setup=\"cooling\") <= 5", "", "rate=10 air=turbulent p.fan=20 p.slot=19");
    assert_eq!(w, "unknown", "{l}");
    let (w, l) = one(&d, "pressure_drop(\"fan\", \"slot\", setup=\"cooling\") <= 8", "", "rate=10 air=turbulent p.fan=20 p.slot=19");
    assert_eq!(w, "pass", "{l}");
}

#[test]
fn turbulent_air_between_walls_decides_nothing_the_walls_could_change() {
    // friction reads up to ten times too high there, and the core too fast
    let d = Dir::new("flow-walls");
    let spec = "rate=10 air=turbulent passage=12 p.fan=20 p.slot=0 wind=9,0,0 rise=20";
    let ask = |c: &str| one(&d, c, "", spec);
    assert_eq!(ask("pressure_drop(\"fan\", \"slot\", setup=\"cooling\") <= 18").0, "unknown", "20 is over 18, the truth may be 2");
    assert_eq!(ask("pressure_drop(\"fan\", \"slot\", setup=\"cooling\") <= 29").0, "pass");
    assert_eq!(ask("pressure_drop(\"fan\", \"slot\", setup=\"cooling\") >= 5").0, "unknown");
    assert_eq!(ask("speed(\"exit\", setup=\"cooling\") >= 5").0, "unknown", "the core may run at 4.7");
    assert_eq!(ask("speed(\"exit\", setup=\"cooling\") >= 3").0, "pass");
    // the fan may give all it can
    assert_eq!(ask("flow_rate(\"slot\", setup=\"cooling\") <= 11.9").0, "unknown");
    assert_eq!(ask("flow_rate(\"slot\", setup=\"cooling\") >= 5.9").0, "pass");
}

#[test]
fn directions_have_a_cone_and_speeds_a_floor() {
    let d = Dir::new("flow-direction");
    let dir = |least: f64| one(&d, &format!("direction(\"exit\", setup=\"cooling\") * [1, 0, 0] >= {least}"), "", "rate=10 wind=3,0,0");
    assert_eq!(dir(0.9).0, "pass");
    assert_eq!(dir(0.9999).0, "unknown", "five degrees either way");
    let (w, l) = one(&d, "direction([50, 20, 30], setup=\"cooling\").x >= 0", "", "rate=10 wind=0,0,0");
    assert!(w == "unknown" && l.contains("still"), "{l}");
    // a point needs a settled run, a probe does not
    let (w, l) = one(&d, "speed([50, 20, 30], setup=\"cooling\") >= 1", "", "rate=10 wind=3,0,0 unsettled=slot");
    assert!(w == "unknown" && l.contains("put a probe() there"), "{l}");
    assert_eq!(one(&d, "speed(\"exit\", setup=\"cooling\") >= 1", "", "rate=10 wind=3,0,0 unsettled=slot").0, "pass");
}

#[test]
fn a_written_limit_holds_a_heated_part() {
    let d = Dir::new("flow-heat");
    let limit = "check(temperature(\"Chip\", setup=\"cooling\") <= 80, \"stays below its limit\");";
    let run = |spec: &str, extra: &str| fake(&["check", &d.write("a.reopenscad", &case(HEAT, extra)), "--all"], spec);
    // nothing tests it unless the file asks
    let o = run("rate=10 t.Chip=150", "");
    assert!(o.code == 0 && o.answer().contains("no checks"), "{}", o.show());
    let o = run("rate=10 t.Chip=50", limit);
    let l = line(&o, "stays below");
    assert!(l.starts_with("  pass  stays below its limit: temperature 50") && l.contains("<= 80") && l.contains("no radiation"), "{l}");
    assert!(line(&run("rate=10 t.Chip=75", limit), "stays below").contains("too close to call"));
    assert!(line(&run("rate=10 t.Chip=150", limit), "stays below").starts_with("  fail"));
    // heat that goes nowhere is not a cool part
    let o = run("rate=10 t.Chip=20", limit);
    assert!(line(&o, "stays below").contains("its heat has nowhere to go"), "{}", o.show());
    // a part without a known conductivity gives no answer
    let f = d.write("b.reopenscad", &case("heat(\"Case\", watts=3);", ""));
    let o = fake(&["measure", &f, "temperature(\"Case\", setup=\"cooling\")"], "rate=10");
    assert!(o.code == 1 && o.stdout.contains("it has no material"), "{}", o.show());
}

/// A body in wind.
fn wind(shape: &str, area: &str, extra: &str) -> String {
    format!("part(\"Body\") {shape}\nflow(\"storm\", {area} grid=4) wind([10, 0, 0]);\n{extra}\n")
}

#[test]
fn forces_come_only_from_sharp_free_standing_shapes() {
    let d = Dir::new("flow-force");
    let cube = "translate([-20, -20, -20]) cube(40);";
    let drag = |shape: &str, area: &str, most: f64| verdict(&d, &wind(shape, area, &format!("check(drag(\"Body\", setup=\"storm\") <= {most}, \"it\");")), "force=0.1,0,0 air=turbulent");
    let (w, l) = drag(cube, "", 0.14);
    assert!(w == "pass" && l.contains("rough estimate"), "{l}");
    assert_eq!(drag(cube, "", 0.12).0, "unknown");
    let (w, l) = drag("sphere(d=40, $fn=64);", "", 10.0);
    assert!(w == "unknown" && l.contains("rounded shape") && l.contains("raw number was 0.1 N"), "{l}");
    let (w, l) = drag(cube, "in=[[-100, -40, -40], [160, 40, 40]],", 10.0);
    assert!(w == "unknown" && l.contains("fills 25 % of the box"), "{l}");
    let (w, l) = drag(cube, "in=[[-15, -100, -100], [160, 100, 100]],", 10.0);
    assert!(w == "unknown" && l.contains("too little air"), "{l}");
    let (w, l) = drag("translate([-20, -10, -20]) cube([40, 20, 40]);", "", 10.0);
    assert!(w == "unknown" && l.contains("5 cells across") && l.contains("grid=2.5"), "{l}");
    // no wind, no force; lift along the wind is not lift
    let f = d.write("n.reopenscad", &case("", "check(drag(\"Case\", setup=\"cooling\") <= 1, \"it\");"));
    let o = fake(&["check", &f], "rate=10");
    assert!(o.code == 2 && o.stdout.contains("has no wind("), "{}", o.show());
    let f = d.write("l.reopenscad", &wind(cube, "", "check(lift(\"Body\", up=[1, 0, 0], setup=\"storm\") <= 1, \"it\");"));
    let o = fake(&["check", &f], "force=0.1,0,0");
    assert!(o.code == 2 && o.stdout.contains("points along the wind"), "{}", o.show());
}

#[test]
fn wrong_names_and_places_are_errors_at_their_line() {
    let d = Dir::new("flow-names");
    for (check, why) in [
        ("flow_rate(\"slit\", setup=\"cooling\") > 1", "did you mean `slot`?"),
        ("flow_rate(\"slot\", setup=\"cool\") > 1", "there is no flow(\"cool\")"),
        ("fan_pressure(\"slot\", setup=\"cooling\") > 1", "is not a fan"),
        ("speed(\"exot\", setup=\"cooling\") > 1", "no probe named \"exot\""),
        ("temperature(\"Chip\", setup=\"cooling\") < 1", "has no heat("),
        ("safety(\"Chip\", setup=\"cooling\") > 1", "is a flow() setup, which has no loads"),
    ] {
        let f = d.write("a.reopenscad", &case("", &format!("check({check}, \"it\");")));
        for solve in [&["check", f.as_str()][..], &["check", f.as_str(), "--no-solve"]] {
            let o = fake(solve, "rate=10");
            assert!(o.code == 2 && o.stdout.contains(why) && o.stdout.contains("a.reopenscad:"), "{check}: {}", o.show());
        }
    }
    let f = d.write("b.reopenscad", &case("", "").replace("[-10, 20, 20]", "[-90, 20, 20]").replace("ambient=20,", "in=[[-30, 0, 0], [80, 40, 40]],"));
    let o = fake(&["check", &f], "rate=10");
    assert!(o.code == 2 && o.stdout.contains("reaches out of the box"), "{}", o.show());
}

#[test]
fn results_are_stored_and_a_change_solves_again() {
    let d = Dir::new("flow-store");
    let check = "check(flow_rate(\"slot\", setup=\"cooling\") >= 5, \"it\");";
    let f = d.write("a.reopenscad", &case("", check));
    let solve = |o: &Out| json(o).get("solves").unwrap().as_arr().unwrap()[0].clone();
    let cached = |o: &Out| solve(o).get("cached").unwrap().as_bool().unwrap();
    // nothing stored: unknown, and nothing solves
    let o = fake(&["check", &f, "--no-solve", "--json"], "rate=10");
    assert!(o.code == 1 && solve(&o).get("missing").unwrap().as_str() == Some("never") && !o.stderr.contains("solve  "), "{}", o.show());
    let first = fake(&["check", &f, "--json"], "rate=10");
    assert!(first.code == 0 && !cached(&first) && first.stderr.contains("solve  flow \"cooling\":"), "{}", first.show());
    assert_eq!(solve(&first).get("kind").unwrap().as_str(), Some("flow"));
    let second = fake(&["check", &f, "--json", "--no-solve"], "rate=10");
    assert!(second.code == 0 && cached(&second), "{}", second.show());
    let checks = |o: &Out| stable(&format!("{}", json(o).get("checks").unwrap()));
    assert_eq!(checks(&first), checks(&second));
    // the number of threads is no part of it; a fan, a grid, a probe or a part is
    assert!(cached(&fake(&["check", &f, "--json", "--jobs", "2"], "rate=10")));
    for (from, to) in [("free=12", "free=13"), ("grid=2", "grid=2.5"), ("[50, 20, 30]", "[50, 20, 29]"), ("ambient=20", "ambient=21"), ("[25, 15, 10]", "[25, 15, 11]")] {
        let f = d.write("a.reopenscad", &case("", check).replace(from, to));
        let o = fake(&["check", &f, "--json", "--no-solve"], "rate=10");
        assert_eq!(solve(&o).get("missing").unwrap().as_str(), Some("changed"), "{to}: {}", o.show());
    }
}

/// The one simulation of a `check --json`.
fn only_solve(o: &Out) -> Json {
    json(o).get("solves").unwrap().as_arr().unwrap()[0].clone()
}
const WANT: &str = "check(flow_rate(\"slot\", setup=\"lid on\") >= 5, \"it\");";
fn manual(extra: &str) -> String {
    case("", extra).replace("flow(\"cooling\",", "flow(\"lid on\", manual=true,")
}
/// The arguments of the command that a line of output ends with, by way of a shell.
fn told(line: &str) -> Vec<String> {
    let command = line.split("to run it: reopenscad ").nth(1).or_else(|| line.split("one at a time: reopenscad ").nth(1)).unwrap_or_else(|| panic!("no command: {line}"));
    let command = command.split("   ").next().unwrap();
    let o = std::process::Command::new("sh").args(["-c", &format!("printf '%s\\n' {command}")]).output().unwrap();
    String::from_utf8(o.stdout).unwrap().lines().map(str::to_string).collect()
}
fn follow(line: &str) -> Out {
    fake(&told(line).iter().map(|s| s.as_str()).collect::<Vec<_>>(), "rate=10")
}

#[test]
fn a_manual_flow_runs_only_when_named() {
    let d = Dir::new("flow-manual");
    let f = d.write("a.reopenscad", &manual(&format!("{WANT}\ncheck(1 < 2, \"other\");")));
    let plain = || fake(&["check", &f], "rate=10");
    // not started, not passed, and told how
    let o = plain();
    let l = line(&o, "  it").to_string();
    assert!(o.code == 1 && !o.stderr.contains("solve  "), "{}", o.show());
    assert!(o.first().starts_with("FAIL") && o.first().contains("1 of 2 checks passed, 1 simulation not run"), "{}", o.show());
    assert!(l.starts_with("  unknown  it: not run, flow \"lid on\" is manual=true"), "{l}");
    assert_eq!(told(&l), ["check", f.as_str(), "--only", "lid on"]);
    let j = fake(&["check", &f, "--json"], "rate=10");
    let s = only_solve(&j);
    assert_eq!((s.get("missing").unwrap().as_str(), s.get("manual").unwrap().as_bool()), (Some("never"), Some(true)));
    let n = |k: &str| json(&j).get("summary").unwrap().get(k).unwrap().as_f64();
    assert_eq!((n("passed"), n("failed"), n("unknown"), n("not_run")), (Some(1.0), Some(0.0), Some(1.0), Some(1.0)));
    // `measure` does not start it either
    let o = fake(&["measure", &f, "flow_rate(\"slot\", setup=\"lid on\")"], "rate=10");
    assert!(o.code == 1 && o.stdout.contains("not run") && !o.stderr.contains("solve  "), "{}", o.show());
    // the command runs it, and from then on a plain check has it, a failing one too
    let o = follow(&l);
    assert!(o.code == 0 && o.stderr.contains("solve  flow \"lid on\":"), "{}", o.show());
    let o = plain();
    assert!(o.code == 0 && !o.stderr.contains("solve  ") && !o.stdout.contains("not run"), "{}", o.show());
    d.write("a.reopenscad", &manual(&WANT.replace(">= 5", ">= 50")));
    let o = plain();
    assert!(o.code == 1 && line(&o, "  it").starts_with("  fail"), "{}", o.show());
    // another shape: the old result does not count
    d.write("a.reopenscad", &manual(WANT).replace("free=12", "free=13"));
    let o = plain();
    assert!(o.code == 1 && line(&o, "  it").contains("not run since the design changed") && !o.stderr.contains("solve  "), "{}", o.show());
}

#[test]
fn the_mark_is_no_part_of_a_result() {
    let d = Dir::new("flow-mark");
    let cached = |text: &str| only_solve(&fake(&["check", &d.write("a.reopenscad", text), "--json", "--no-solve"], "rate=10")).get("cached").unwrap().as_bool();
    let (with, without) = (manual(WANT), manual(WANT).replace(" manual=true,", ""));
    assert_eq!(fake(&["check", &d.write("a.reopenscad", &without)], "rate=10").code, 0);
    assert_eq!((cached(&with), cached(&with.replace("manual=true", "manual=false")), cached(&without)), (Some(true), Some(true), Some(true)));
}

#[test]
fn a_manual_flow_that_no_check_reads_is_still_told() {
    let d = Dir::new("flow-manual-unread");
    let f = d.write("a.reopenscad", &manual("check(1 < 2, \"other\");"));
    let o = fake(&["check", &f], "rate=10");
    assert!(o.code == 0 && o.first().contains("1 of 1 check passed, 1 simulation not run"), "{}", o.show());
    assert_eq!(told(line(&o, "  note  not run"))[2..], ["--only", "lid on"]);
}

#[test]
fn the_command_for_a_manual_flow_is_for_the_same_variant() {
    let d = Dir::new("flow-manual-variant");
    let text = format!("up = 0;\n{}", manual(WANT)).replace("[25, 15, 10]", "[25, 15, 10 + up]");
    let f = d.write("it's a.reopenscad", &text);
    let also = "check(up < 9, \"low\");";
    let run = |a: &[&str]| fake(&[&["check", f.as_str()], a].concat(), "rate=10");
    let o = run(&["-D", "up=1", "--also", also]);
    let l = line(&o, "  it").to_string();
    assert_eq!(told(&l), ["check", f.as_str(), "-D", "up=1", "--also", also, "--only", "lid on"]);
    assert_eq!(follow(&l).code, 0);
    assert_eq!((run(&["-D", "up=1"]).code, run(&[]).code), (0, 1));
    // a range starts nothing, and says so
    let o = run(&["-D", "up=1:1:3"]);
    assert!(o.code == 1 && !o.stderr.contains("solve  flow"), "{}", o.show());
    let l = line(&o, "  note  flow").to_string();
    assert!(l.contains("was not run at 2 of 3 values"), "{l}");
    assert_eq!(told(&l), ["check", f.as_str(), "-D", "up=2", "--only", "lid on"]);
}

#[test]
fn the_time_limit_ends_a_solve_without_a_stored_answer() {
    let d = Dir::new("flow-limit");
    let f = d.write("a.reopenscad", &case("", "check(flow_rate(\"slot\", setup=\"cooling\") >= 5, \"it\");"));
    let spec = "rate=10 sleep=20";
    let t = std::time::Instant::now();
    let o = fake(&["check", &f, "--solve-limit", "0.5"], spec);
    assert!(o.code == 1 && line(&o, "  it").contains("solve stopped after 0.5 s") && t.elapsed().as_secs() < 15, "{}", o.show());
    assert!(o.first().contains("a stopped solve is not kept"), "{}", o.show());
    let o = fake(&["check", &f, "--no-solve"], spec);
    assert!(line(&o, "  it").contains("not solved"), "{}", o.show());
}

#[test]
fn a_typical_fan_is_named_and_widens_the_band() {
    let d = Dir::new("flow-typical");
    let text = case("", "check(flow_rate(\"slot\", setup=\"cooling\") >= 5.5, \"it\");").replace("d=30, free=12, pressure=30", "type=\"60x25\"").replace("[-10, 20, 20]", "[-20, 20, 20]");
    let (w, l) = verdict(&d, &text, "rate=10 air=turbulent");
    assert!(w == "pass" && l.contains("10 ± 4") && l.contains("typical fan, not yours"), "{l}");
}

#[test]
fn measure_shows_bands_and_info_lists_the_flow() {
    let d = Dir::new("flow-measure");
    let f = d.write("a.reopenscad", &case(HEAT, ""));
    let o = fake(&["measure", &f, "flow_rate(\"slot\", setup=\"cooling\")", "velocity(\"exit\", setup=\"cooling\")"], "rate=10 wind=3,0,0");
    assert!(o.code == 0 && o.stdout.contains("= 10 ± 3"), "{}", o.show());
    let o = fake(&["info", &f], "");
    assert!(o.stdout.contains("fan \"fan\", gate \"slot\", 3 W in \"Chip\", 1 probe"), "{}", o.show());
}

#[test]
fn a_stored_flow_is_drawn() {
    let d = Dir::new("flow-draw");
    let f = d.write("a.reopenscad", &case(HEAT, ""));
    let png = d.path("a.png");
    let o = fake(&["render", &f, "--flow", "cooling", "-o", &png], "rate=10");
    assert!(o.code == 2 && o.stdout.contains("no stored result"), "{}", o.show());
    fake(&["check", &f], "rate=10");
    for more in [&[][..], &["--show", "speed"], &["--show", "pressure", "--cut", "z=20"], &["--show", "temperature"]] {
        let _ = std::fs::remove_file(&png);
        let o = fake(&[&["render", &f, "--flow", "cooling", "-o", &png, "--size", "500x400"], more].concat(), "rate=10");
        assert!(o.code == 0 && std::fs::metadata(&png).is_ok_and(|m| m.len() > 1000), "{more:?}: {}", o.show());
    }
    let o = fake(&["render", &f, "--flow", "cooling", "--show", "speed", "--cut", "z=900", "-o", &png], "rate=10");
    assert!(o.code == 3 && o.stderr.contains("the box of flow"), "{}", o.show());
}

/// What the solve says on stderr of where it ran, without the start of the line.
fn paths(o: &Out) -> Vec<String> {
    o.stderr.lines().filter_map(|l| l.strip_prefix("solve  flow \"cooling\": on the ")).map(String::from).collect()
}
fn first_flow(o: &Out) -> Json {
    let j = json(o);
    j.get("simulations").or_else(|| j.get("solves")).unwrap().as_arr().unwrap()[0].clone()
}
fn ran(o: &Out) -> (Option<String>, Option<String>) {
    let f = first_flow(o);
    let t = |k: &str| f.get(k).unwrap().as_str().map(String::from);
    (t("ran_on"), t("fell_back"))
}

#[test]
fn a_flow_says_where_it_ran_and_why() {
    let text = case("", "check(flow_rate(\"slot\", setup=\"cooling\") >= 1, \"it\");");
    let some = |t: &str| Some(t.to_string());
    let none = "no graphics processor on this computer";
    let mid = "the graphics processor stopped at step 3; the processor went on from there";
    for (spec, more, said, where_, why) in [
        ("gpu=Apple_M2", &["--gpu"][..], vec!["graphics processor (Apple M2)".to_string()], "gpu", None),
        ("", &["--gpu"][..], vec![format!("processor: {none}")], "processor", some(none)),
        ("gpu=Apple_M2 falls=0", &["--gpu"][..], vec!["processor: not enough memory for this grid".to_string()], "processor", some("not enough memory for this grid")),
        ("gpu=Apple_M2 falls=3 sleep=0.1", &["--gpu"][..], vec!["graphics processor (Apple M2)".to_string(), format!("processor: {mid}")], "processor", some(mid)),
        ("gpu=Apple_M2", &["--no-gpu"][..], vec!["processor".to_string()], "processor", None),
    ] {
        let d = Dir::new("flow-path");
        let f = d.write("a.reopenscad", &text);
        let args = |last: &[&'static str]| -> Vec<String> { ["check", &f, "--json"].iter().chain(more).chain(last).map(|s| s.to_string()).collect() };
        let go = |a: &[String]| fake(&a.iter().map(|s| s.as_str()).collect::<Vec<_>>(), spec);
        let o = go(&args(&[]));
        assert_eq!((o.code, paths(&o)), (0, said), "{spec} {more:?}: {}", o.show());
        assert_eq!(ran(&o), (some(where_), why.clone()), "{spec} {more:?}");
        // the stored result still knows
        let o = go(&args(&[]));
        assert!(first_flow(&o).get("cached").unwrap().as_bool() == Some(true) && paths(&o).is_empty(), "{}", o.show());
        assert_eq!(ran(&o), (some(where_), why.clone()));
        // it is found whatever is asked for now, but not while the graphics processor is on trial
        let o = go(&args(&["--no-gpu"]));
        let same = reopenscad::flowing::GPU_BY_DEFAULT || more == ["--no-gpu"];
        assert_eq!(first_flow(&o).get("cached").unwrap().as_bool(), Some(same), "{}", o.show());
    }
}

#[test]
fn the_variable_turns_the_graphics_processor_off() {
    let d = Dir::new("flow-off");
    let f = d.write("a.reopenscad", &case("", "check(flow_rate(\"slot\", setup=\"cooling\") >= 1, \"it\");"));
    let o = canned::command(&["check", &f], "gpu=Apple_M2").env("REOPENSCAD_NO_GPU", "1").output().unwrap();
    let said = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(said.lines().any(|l| l == "solve  flow \"cooling\": on the processor"), "{said}");
    // a flag beats the variable
    let o = canned::command(&["check", &f, "--gpu"], "gpu=Apple_M2 rate=11").env("REOPENSCAD_NO_GPU", "1").output().unwrap();
    assert!(String::from_utf8_lossy(&o.stderr).contains("on the graphics processor (Apple M2)"));
    let o = canned::command(&["check", &f], "gpu=Apple_M2 rate=12").env("REOPENSCAD_GPU", "1").output().unwrap();
    assert!(String::from_utf8_lossy(&o.stderr).contains("on the graphics processor (Apple M2)"));
    let o = fake(&["check", &f], "gpu=Apple_M2 rate=13");
    assert_eq!(o.stderr.contains("on the graphics processor"), reopenscad::flowing::GPU_BY_DEFAULT, "{}", o.show());
    let v = |env: &[(&str, &str)]| run_env(&["--version"], env).stdout;
    assert!(v(&[("REOPENSCAD_NO_GPU", "1")]).contains("airflow    runs on the processor: turned off by REOPENSCAD_NO_GPU"));
    assert!(v(&[]).lines().any(|l| l.starts_with("airflow    runs on the ")), "{}", v(&[]));
}

/// The time told before a solve is that of the path that will run.
#[test]
fn each_path_has_its_own_pace() {
    let d = Dir::new("flow-pace");
    let f = |n: usize| d.write(&format!("{n}.reopenscad"), &case("", &format!("check(flow_rate(\"slot\", setup=\"cooling\") >= {n}, \"it\");")));
    let store = d.0.join(".cache/solved/airflow-speed.json");
    let kept = || Json::parse(&std::fs::read_to_string(&store).unwrap()).unwrap();
    let count = |k: &str| kept().get(k).and_then(|l| l.as_arr().map(|l| l.len())).unwrap_or(0);
    fake(&["check", &f(1), "--gpu"], "gpu=Apple_M2 sleep=0.3");
    assert_eq!((count("gpu"), count("processor")), (1, 0));
    fake(&["check", &f(2), "--no-gpu"], "sleep=0.31");
    assert_eq!((count("gpu"), count("processor")), (1, 1));
    // one that changed in the middle is the pace of neither
    fake(&["check", &f(3), "--gpu"], "gpu=Apple_M2 falls=3 sleep=0.32");
    assert_eq!((count("gpu"), count("processor")), (1, 1));
    // slow on one, quick on the other: the time told differs
    std::fs::write(&store, r#"{"gpu":[1e9],"processor":[1e5]}"#).unwrap();
    let told = |spec: &str, more: &[&str]| {
        let o = fake(&[&["check", &f(4)], more].concat(), spec);
        o.stderr.lines().find(|l| l.contains("it ends when the averages")).unwrap_or_else(|| panic!("{}", o.show())).to_string()
    };
    let (quick, slow) = (told("gpu=Apple_M2 rate=11", &["--gpu"]), told("gpu=Apple_M2 rate=12", &["--no-gpu"]));
    assert!(quick != slow && (slow.contains(" min") || slow.contains(" h")) && !quick.contains(" min"), "{quick}\n{slow}");
}

/// The engine itself, made to fail on the graphics processor in each way it can: the processor
/// gives the answer, and the person is told why.
#[test]
fn every_failure_of_the_graphics_processor_ends_with_an_answer() {
    let text = "part(\"Duct\") difference() { translate([-1, -12, -12]) cube([42, 24, 24]); translate([-2, -10, -10]) cube([44, 20, 20]); }\n\
        flow(\"through\", grid=2, in=[[-4, -16, -16], [60, 16, 16]]) {\n\
          inlet(\"in\", at=frame([2, 0, 0], [0, 90, 0]), size=[20, 20], rate=2);\n\
          gate(\"out\", at=frame([36, 0, 0], [0, 90, 0]), size=[20, 20]);\n\
        }\n";
    let mut answers = Vec::new();
    for how in ["NoDevice", "Kernel", "Memory", "SelfCheck", "MidRun:20"] {
        let d = Dir::new("flow-real");
        let o = fake(&["check", &d.write("a.reopenscad", text), "--json", "--gpu"], &format!("real={how}"));
        assert!(o.stdout.starts_with('{') && !o.stdout.contains("\"solves\":[]"), "{how}: {}", o.show());
        let f = first_flow(&o);
        assert_eq!((o.code, f.get("status").unwrap().as_str()), (0, Some("solved")), "{how}: {}", o.show());
        let (on, why) = ran(&o);
        assert!(on.as_deref() == Some("processor") && why.is_some_and(|w| !w.is_empty() && !w.ends_with('.')), "{how}: {}", o.show());
        answers.push(["fastest", "steps", "cells"].map(|k| f.get(k).unwrap().as_f64().unwrap()));
    }
    assert!(answers.iter().all(|a| *a == answers[0]), "{answers:?}");
}

/// The page reads where a solve runs from its first moment on, and hears of a change.
#[test]
fn the_record_of_a_running_solve_says_where_it_runs() {
    let d = Dir::new("flow-record");
    let f = d.write("a.reopenscad", &case("", "check(flow_rate(\"slot\", setup=\"cooling\") >= 1, \"it\");"));
    reopenscad::activity::listen(std::path::Path::new(&f));
    let mut child = canned::command(&["check", &f, "--gpu"], "gpu=Apple_M2 falls=60 sleep=2").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut seen: Vec<(String, String, String)> = Vec::new();
    loop {
        let over = child.try_wait().unwrap().is_some();
        for r in reopenscad::progress::recent(std::path::Path::new(&f)).as_arr().unwrap() {
            for s in r.get("solves").unwrap().as_arr().unwrap() {
                let t = |k: &str| s.get(k).and_then(|x| x.as_str()).unwrap_or("-").to_string();
                let now = (t("status"), t("ran_on"), t("fell_back"));
                if seen.last() != Some(&now) {
                    seen.push(now);
                }
            }
        }
        if over {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let why = "the graphics processor stopped at step 60; the processor went on from there";
    let all = [("running", "gpu", "-"), ("running", "processor", why), ("solved", "processor", why)].map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()));
    // the very first look may come before the path is known
    assert!(seen.ends_with(&all) && seen.len() <= 4, "{seen:?}");
}
