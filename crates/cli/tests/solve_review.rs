//! Regression tests for the findings of a review: ways in which a solver check could
//! say PASS without having proved it.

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

const MAT: &str = "$material = material(\"PETG\", infill=40, walls=3);\n";
const WALL: &str = "part(\"Wall\", ref=true) translate([-10, -20, -20]) cube([10, 60, 60]);\n";
const ARM: &str = "part(\"Arm\", print=[90, 0, 0]) cube([100, 20, 10]);\n";
const PUSH: &str = "force(\"Arm\", [0, 0, -20], in=[[90, 0, 10], [100, 20, 10]]);";
/// Short names for the readings of setup "s".
const D: &str = "deflection(\"Arm\", setup=\"s\")";
const S: &str = "safety(\"Arm\", setup=\"s\")";
const R: &str = "reaction(\"Arm\", setup=\"s\")";

fn setup(name: &str, more: &str) -> String {
    format!("loads(\"{name}\", lasting=\"sustained\"{more}) {{ fix(\"Arm\", on=\"Wall\"); {PUSH} }}\n")
}

/// The arm on its wall with one setup "s" and these checks: D, S and R are replaced.
fn design(extra: &str, checks: &[&str]) -> String {
    let words = |c: &str| c.replace("#D", D).replace("#S", S).replace("#R", R);
    let list: String = checks.iter().enumerate().map(|(i, c)| format!("check({}, \"c{i}\");\n", words(c))).collect();
    format!("{MAT}{WALL}{ARM}{extra}{list}")
}

/// `pass`, `fail` or `unknown` for each check c0, c1, ...
fn statuses(o: &Out, n: usize) -> Vec<String> {
    (0..n)
        .map(|i| {
            let tag = format!("  c{i}: ");
            let l = o.stdout.lines().find(|l| l.contains(&tag) || l.contains(&format!("  c{i} (")) || l.contains(&format!("  c{i} at "))).unwrap_or_else(|| panic!("no c{i}: {}", o.show()));
            l.trim().split(' ').next().unwrap().to_string()
        })
        .collect()
}

fn judge(d: &Dir, extra: &str, checks: &[&str], spec: &str) -> Vec<String> {
    let f = d.write("j.reopenscad", &design(extra, checks));
    let o = fake(&["check", &f, "--all"], spec);
    statuses(&o, checks.len())
}

fn json(o: &Out) -> Json {
    Json::parse(o.stdout.trim()).unwrap_or_else(|e| panic!("{e}: {}", o.show()))
}

fn table(d: &Dir, spec: &str, extra: &str, rows: &[(&str, &str)]) {
    let conds: Vec<&str> = rows.iter().map(|r| r.0).collect();
    let got = judge(d, extra, &conds, spec);
    let wrong: Vec<String> = rows.iter().zip(&got).filter(|(r, g)| r.1 != g.as_str()).map(|(r, g)| format!("{}: {g}, should be {}", r.0, r.1)).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---------- 1: one state for geometry and loads ----------

const STOP: &str = "part(\"Stop\", ref=true) translate([110, 0, 0]) cube([5, 20, 10]);\nstate(\"near\") move(\"Stop\", [-9, 0, 0]);\nstate(\"far\") move(\"Stop\", [9, 0, 0]);\n";

#[test]
fn geometry_and_loads_of_one_check_share_the_state() {
    let d = Dir::new("rev-state");
    // the gap is 10 mm assembled and 1 mm where the setup is solved; the arm sags 2 mm
    let near = format!("{STOP}{}", setup("s", ", state=\"near\""));
    table(
        &d,
        "deflection=2:0.1 safety=9:0.1",
        &near,
        &[
            ("#D < gap(\"Arm\", \"Stop\")", "fail"),
            ("gap(\"Arm\", \"Stop\") > #D", "fail"),
            ("gap(\"Arm\", \"Stop\") > 5 || #D < 1", "fail"),
            ("#D < 1 || gap(\"Arm\", \"Stop\") > 5", "fail"),
            ("gap(\"Arm\", \"Stop\") > 5 && #D < 3", "fail"),
            ("gap(\"Arm\", \"Stop\") < 5 ? #D < 3 : false", "pass"),
            ("gap(\"Arm\", \"Stop\") > 5", "pass"),
        ],
    );
    // the other state given by hand contradicts the setup
    let f = d.write("x.reopenscad", &format!("{}check({D} < 3, \"c\", state=\"assembled\");", design(&near, &[])));
    let o = fake(&["check", &f], "deflection=2:0.1");
    assert!(o.code == 2 && o.stdout.contains("belongs to state \"near\""), "{}", o.show());
    // two setups in two states leave no one place for the parts
    let two = format!("{near}{}", setup("t", ", state=\"far\""));
    for c in ["#D < gap(\"Arm\", \"Stop\") && deflection(\"Arm\", setup=\"t\") < 3", "gap(\"Arm\", \"Stop\") > 5 || deflection(\"Arm\", setup=\"t\") < #D"] {
        let f = d.write("two.reopenscad", &design(&two, &[c]));
        let o = fake(&["check", &f], "deflection=2:0.1");
        assert!(o.code == 2 && o.stdout.contains("\"near\"") && o.stdout.contains("\"far\""), "{c}: {}", o.show());
    }
    // without geometry they may be compared
    let c = ["#D < 3 && deflection(\"Arm\", setup=\"t\") < 3"];
    assert_eq!(judge(&d, &two, &c, "deflection=2:0.1"), ["pass"]);
    // `measure` binds the same way
    let f = d.write("m.reopenscad", &design(&near, &[]));
    let value = |e: &str| json(&fake(&["measure", &f, e, "--json"], "deflection=2:0.1")).get("values").unwrap().as_arr().unwrap()[0].get("value").unwrap().as_f64().unwrap();
    assert!((value(&format!("gap(\"Arm\", \"Stop\") - {D}")) + 1.0).abs() < 1e-6, "{}", value(&format!("gap(\"Arm\", \"Stop\") - {D}")));
    assert!((value("gap(\"Arm\", \"Stop\")") - 10.0).abs() < 1e-6);
}

// ---------- 2: hidden parts hold nothing ----------

#[test]
fn a_hidden_part_holds_and_pushes_nothing() {
    let d = Dir::new("rev-hidden");
    let seat = "at=frame([50, 10, 10], [0, 0, 0]), head=8, d=4";
    for (statement, verb) in [
        ("fix(\"Arm\", on=\"Wall\");", "fix"),
        ("fix(\"Arm\", in=[[0, 0, 0], [0, 20, 10]]); rest(\"Arm\", on=\"Wall\");", "rest"),
        (&format!("screw(\"Arm\", {seat}, into=\"Wall\");"), "screw"),
        ("fix(\"Arm\", in=[[100, 0, 0], [100, 20, 10]]); force(\"Arm\", [0, 0, -20], on=\"Wall\");", "force"),
        ("fix(\"Arm\", in=[[100, 0, 0], [100, 20, 10]]); pressure(\"Arm\", 0.1, on=\"Wall\");", "pressure"),
        ("fix(\"Arm\", in=[[100, 0, 0], [100, 20, 10]]); torque(\"Arm\", [100, 0, 0], on=\"Wall\");", "torque"),
    ] {
        let text = |state: &str| format!("{MAT}{WALL}{ARM}state(\"away\") hide(\"Wall\");\nloads(\"s\", lasting=\"short\"{state}) {{\n{statement}\n{PUSH}\n}}\n");
        let f = d.write("h.reopenscad", &text(", state=\"away\""));
        let o = fake(&["check", &f], "safety=9:0.1");
        assert!(o.code == 2 && o.stdout.contains(&format!("{verb}(")) && o.stdout.contains("\"Wall\" is hidden in state \"away\"") && o.stdout.contains("h.reopenscad:6"), "{verb}: {}", o.show());
        let f = d.write("h.reopenscad", &text(""));
        assert_eq!(fake(&["check", &f], "safety=9:0.1").code, 0, "{verb} in sight");
    }
}

// ---------- 3, 4, 5, 9: every combination within the bands ----------

#[test]
fn a_failure_inside_the_band_is_not_a_pass() {
    let d = Dir::new("rev-inside");
    table(
        &d,
        "deflection=2.03:0.14 safety=12.4:1.6",
        &setup("s", ""),
        &[
            ("abs(#D - 2) > 0.01", "unknown"),
            ("max(#D - 2, 2 - #D) > 0.01", "unknown"),
            ("min(#D - 2, 2 - #D) < -0.01", "unknown"),
            ("#D > 2.01 || #D < 1.99", "unknown"),
            ("!(#D >= 1.99 && #D <= 2.01)", "unknown"),
            ("#D != 2", "unknown"),
            ("(#D > 1.99 && #D < 2.01) ? false : true", "unknown"),
            ("(#D - 2) ^ 2 > 0.0001", "unknown"),
            ("[for (x = [#D - 2]) x * x][0] > 0.0001", "unknown"),
            ("sin(#D * 90) < -0.001 || sin(#D * 90) > 0.001", "unknown"),
            ("str(#D) != \"2\"", "unknown"),
            ("len([for (k = [0 : 9]) if (abs(#D - 2) < 0.01) k]) == 0", "unknown"),
            ("search(2, [#D]) == []", "unknown"),
            ("[#D, 1] != [2, 1]", "unknown"),
            ("floor(#D) == 2", "unknown"),
            ("1 / (#D - 2) != 0", "unknown"),
            // one-sided controls: these are proved
            ("#D < 2.2", "pass"),
            ("#D > 2.2", "fail"),
            ("2 * #D + 1 <= 5.4", "pass"),
            ("abs(#D - 2) < 0.2", "pass"),
            ("max(#D, 1) <= 2.2 && min(#D, 5) >= 1.8", "pass"),
            ("!(#D > 2.2)", "pass"),
            ("#D > 2.2 || #D < 2.18", "pass"),
            ("#D != 3 && #D ^ 2 < 5", "pass"),
            ("#D < 2.2 ? #S > 10 : false", "pass"),
            ("max([for (k = [1, 2]) k * #D]) < 4.4", "pass"),
            ("sqrt(#D) < 1.5 && norm([#D, 0]) < 2.2", "pass"),
            ("#S / #D > 4.9", "pass"),
            ("floor(#D) >= 1", "pass"),
        ],
    );
}

#[test]
fn a_reading_behind_a_short_circuit_counts() {
    let d = Dir::new("rev-short");
    let rows = [
        ("#D < 2.1 || #S >= 12", "unknown"),
        ("#S >= 12 || #D < 2.1", "unknown"),
        ("!(#D >= 2.1 && #S < 12)", "unknown"),
        ("#D < 2.1 ? true : #S >= 12", "unknown"),
        ("#D < 2.1 || #S >= 10", "pass"),
    ];
    table(&d, "deflection=2.03:0.14 safety=12.4:1.6", &setup("s", ""), &rows);
    // the finer grid does not settle it either; and a grid the design asks for is not refined
    table(&d, "deflection=2.03:0.14 safety=12.4:1.6 fine=0.5", &setup("s", ""), &rows[..1]);
    table(&d, "deflection=2.03:0.14 safety=12.4:1.6", &format!("$grid = 0.5;\n{}", setup("s", "")), &rows[..1]);
    // it does settle this one
    table(&d, "deflection=2.03:0.14 safety=12.4:1.6 fine=0.05", &setup("s", ""), &rows[..1].iter().map(|r| (r.0, "pass")).collect::<Vec<_>>());
}

#[test]
fn components_and_setups_go_their_own_way() {
    let d = Dir::new("rev-mixed");
    // R = [0, 0, 20] ± 0.1 each
    table(
        &d,
        "deflection=1:0.1",
        &setup("s", ""),
        &[
            ("abs(#R.x - #R.z + 20) < 0.15", "unknown"),
            ("abs(#R[0] - #R[2] + 20) < 0.25", "pass"),
            ("norm(#R) < 20.05", "unknown"),
            ("norm(#R) < 20.3 && #R.z > 19.8", "pass"),
            ("#R * [1, 0, -1] < -19.85", "unknown"),
        ],
    );
    let seven: String = (1..=7).map(|i| setup(&format!("s{i}"), "").replace("-20]", &format!("-{}]", 20 + i))).collect();
    let r = |i: usize| format!("deflection(\"Arm\", setup=\"s{i}\")");
    let sum = format!("{} + {} + {} - {} - {} - {} + {}", r(1), r(2), r(3), r(4), r(5), r(6), r(7));
    // 1 ± 0.7
    table(&d, "deflection=1:0.1", &seven, &[(&format!("{sum} < 1.5"), "unknown"), (&format!("{sum} < 1.71"), "pass"), (&format!("{sum} > 1.75"), "fail")]);
}

// ---------- 6: a condition is judged as it is written, and never passes unsolved ----------

#[test]
fn an_unsolved_reading_never_passes() {
    let d = Dir::new("rev-cover");
    let f = d.write("c.reopenscad", &design(&setup("s", ""), &["#S >= 2", "#S <= 50", "#S >= 2 || #D < 2.5", "min([for (s = [\"s\"]) safety(\"Arm\", setup=s)]) > 0.9"]));
    let o = fake(&["check", &f, "--all"], "safety=1.1:0.14 deflection=1:0.1");
    assert_eq!(statuses(&o, 4), ["fail", "pass", "pass", "pass"], "{}", o.show());
    let o = fake(&["check", &f, "--all", "--no-solve"], "safety=77:1 deflection=1:0.1");
    assert_eq!((o.code, statuses(&o, 4)), (1, vec!["unknown".to_string(); 4]), "{}", o.show());
}

// ---------- 7: no canned answers in the tool that is shipped ----------

#[test]
fn the_shipped_program_has_no_canned_engine() {
    let d = Dir::new("rev-ship");
    let f = d.write("a.reopenscad", &format!("$grid = 4;\n{}", design(&setup("s", ""), &[])));
    let o = run_env(&["check", &f, "--all"], &[("REOPENSCAD_DEV_FAKE_SOLVER", "safety=777:1")]);
    assert!(!o.stdout.contains("777"), "{}", o.show());
    let bytes = std::fs::read(bin()).unwrap();
    let has = |t: &str| bytes.windows(t.len()).any(|w| w == t.as_bytes());
    assert!(has("too close to call") && !has("DEV_FAKE_SOLVER"));
}

// ---------- 10, 11, 12: places ----------

#[test]
fn a_point_off_the_surface_has_no_displacement() {
    let d = Dir::new("rev-place");
    let f = d.write("p.reopenscad", &design(&setup("s", ""), &[]));
    let ask = |at: &str| fake(&["measure", &f, &format!("displacement(\"Arm\", at={at}, setup=\"s\")")], "deflection=2:0.1");
    for (at, off) in [("[60, 10, 5]", "5 mm"), ("[60, 10, 10.49]", "0.49 mm"), ("[60, 10, 9.6]", "0.4 mm")] {
        let o = ask(at);
        assert!(o.code == 2 && o.stdout.contains("is not on the surface of \"Arm\"") && o.stdout.contains(off), "{at}: {}", o.show());
    }
    // on a face, an edge and a corner: 1.2 mm at 60 % of the way
    for at in ["[60, 10, 10]", "[60, 0, 10]", "[60, 7.77, 0]"] {
        assert!(ask(at).stdout.contains("-1.20 ± 0.08"), "{at}: {}", ask(at).show());
    }
    assert!(ask("[100, 20, 10]").stdout.contains("-2.0"));
}

#[test]
fn a_selection_that_misses_or_has_no_area_is_an_error() {
    let d = Dir::new("rev-select");
    let error = |statement: &str| -> String {
        let f = d.write("s.reopenscad", &format!("{MAT}{WALL}{ARM}loads(\"s\", lasting=\"short\") {{\n{statement}\n{PUSH}\n}}\n"));
        let o = fake(&["check", &f], "safety=9:1");
        assert_eq!(o.code, 2, "{statement}: {}", o.show());
        assert!(o.stdout.contains("s.reopenscad:5"), "{}", o.show());
        o.stdout
    };
    // one of two frames beside the part
    let e = error("fix(\"Arm\", at=[frame([0, 10, 5], [0, -90, 0]), frame([500, 10, 5])], d=6);");
    assert!(e.contains("none within 3 mm of [500.0, 10.0, 5.0]"), "{e}");
    // a flat box across the part cuts it in lines only, and one along an edge touches a line
    for b in ["[[60, -1, -1], [60, 21, 11]]", "[[10, 0, 10], [90, 0, 10]]", "[[0, 0, 10], [0, 20, 10]]"] {
        let e = error(&format!("fix(\"Arm\", in={b});"));
        assert!(e.contains("only a line"), "{b}: {e}");
    }
    // a flat box on a face is fine
    let f = d.write("s.reopenscad", &format!("{MAT}{WALL}{ARM}loads(\"s\", lasting=\"short\") {{\nfix(\"Arm\", in=[[0, 0, 0], [0, 20, 10]]);\n{PUSH}\n}}\n"));
    assert_eq!(fake(&["check", &f], "safety=9:1").code, 0);
    // on= reaches 0.05 mm, as the guide says
    for (away, ok) in [(0.04, true), (0.06, false)] {
        let f = d.write("s.reopenscad", &format!("{MAT}{}{ARM}{}", WALL.replace("translate([-10", &format!("translate([-{}", 10.0 + away)), setup("s", "")));
        let o = fake(&["check", &f], "safety=9:1");
        assert_eq!(o.code, if ok { 0 } else { 2 }, "{away}: {}", o.show());
    }
}

#[test]
fn a_mount_between_two_and_a_light_one_are_read_honestly() {
    let d = Dir::new("rev-react");
    let holds = "loads(\"s\", lasting=\"short\") {\nfix(\"Arm\", in=[[0, 0, 0], [0, 20, 10]]);\nfix(\"Arm\", in=[[100, 0, 0], [100, 20, 10]]);\nforce(\"Arm\", [0, 0, -100.1], in=[[40, 0, 10], [60, 20, 10]]);\n}\n";
    let f = d.write("r.reopenscad", &design(holds, &["reaction(\"Arm\", setup=\"s\", at=[95, 10, 5]).z < 0.2"]));
    let spec = "safety=9:1 pull=100,0.1";
    let o = fake(&["measure", &f, "reaction(\"Arm\", setup=\"s\", at=[50, 10, 5])"], spec);
    assert!(o.code == 2 && o.stdout.contains("as near to \"fix 1\" as to \"fix 2\""), "{}", o.show());
    // 0.1 N beside 100 N: the error is that of the whole, 0.5 N
    let o = fake(&["measure", &f, "reaction(\"Arm\", setup=\"s\", at=[95, 10, 5]).z", "--json"], spec);
    let v = json(&o).get("values").unwrap().as_arr().unwrap()[0].clone();
    let num = |k: &str| v.get(k).unwrap().as_f64().unwrap();
    assert!((num("value") - 0.1).abs() < 1e-9 && num("high") > 0.55 && num("high") < 0.65, "{}", o.show());
    assert_eq!(statuses(&fake(&["check", &f, "--all"], spec), 1), ["unknown"]);
}

// ---------- 13, 14: the store ----------

fn cached(o: &Out) -> bool {
    json(o).get("solves").unwrap_or_else(|| panic!("{}", o.show())).as_arr().unwrap()[0].get("cached").unwrap().as_bool().unwrap()
}

#[test]
fn another_engine_version_leaves_the_store_alone() {
    let d = Dir::new("rev-versions");
    let f = d.write("v.reopenscad", &design(&setup("s", ""), &["#S >= $safety"]));
    let check = |spec: &str| fake(&["check", &f, "--json"], spec);
    assert!(!cached(&check("safety=3:0.1")));
    assert!(!cached(&check("safety=4:0.1")));
    assert!(cached(&check("safety=3:0.1")) && cached(&check("safety=4:0.1")), "both versions keep their results");
    // a file that an interrupted run left half written is not read, and goes away
    let mut dirs: Vec<_> = std::fs::read_dir(d.0.join(".cache/solves")).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    assert_eq!(dirs.len(), 2);
    for v in &dirs {
        let one = std::fs::read_dir(v).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "solve")).unwrap();
        let bytes = std::fs::read(&one).unwrap();
        let part = one.with_extension("tmp99999999");
        std::fs::write(&part, &bytes[..bytes.len() / 2]).unwrap();
        std::fs::File::options().write(true).open(&part).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7200)).unwrap();
        std::fs::write(&one, &bytes[..bytes.len() / 2]).unwrap();
    }
    assert!(!cached(&check("safety=3:0.1")) && cached(&check("safety=3:0.1")), "solved again, and kept again");
    check("safety=4:0.1");
    let left = |ext: &str| dirs.iter().flat_map(|v| std::fs::read_dir(v).unwrap().flatten()).filter(|e| e.file_name().to_string_lossy().contains(ext)).count();
    assert_eq!(left(".tmp"), 0);
    // a changed factor is judged again without a solve
    let o = fake(&["check", &f, "--json", "-D", "$safety=3.5"], "safety=3:0.1");
    assert!(cached(&o) && o.code == 1, "{}", o.show());
}

#[test]
fn two_runs_share_one_solve_and_the_limit_covers_the_wait() {
    let d = Dir::new("rev-wait");
    let f = d.write("w.reopenscad", &design(&setup("s", ""), &["#S >= 2"]));
    let spec = "safety=3:0.1 sleep=3";
    std::thread::scope(|s| {
        let first = s.spawn(|| fake(&["check", &f, "--json"], spec));
        std::thread::sleep(std::time::Duration::from_millis(1200));
        let same = s.spawn(|| fake(&["check", &f, "--json"], spec));
        let t = std::time::Instant::now();
        let o = fake(&["check", &f, "--solve-limit", "0.3", "--all"], spec);
        assert!(o.code == 1 && o.stdout.contains("(--solve-limit)"), "{}", o.show());
        assert!(t.elapsed().as_secs_f64() < 1.6, "it stopped waiting: {:?}", t.elapsed());
        assert!(!cached(&first.join().unwrap()));
        let same = same.join().unwrap();
        assert!(cached(&same) && same.stderr.contains("waiting"), "{}", same.show());
    });
    // a stopped run stores nothing, and the next one solves
    let g = d.write("g.reopenscad", &design(&setup("s", "").replace("-20]", "-30]"), &[]));
    assert_eq!(fake(&["check", &g, "--timeout", "0.5"], spec).code, 2);
    let o = fake(&["check", &g, "--json"], spec);
    assert!(!cached(&o) && o.code == 0, "{}", o.show());
}

#[test]
fn everything_that_changes_the_answer_changes_the_key() {
    let d = Dir::new("rev-key");
    let base = format!(
        "$grid = 0.5;\n{WALL}part(\"Arm\", print=[90, 0, 0], material=material(\"PETG\", infill=40, walls=3, top=4, bottom=2)) cube([100, 20, 10]);\nstate(\"open\") move(\"Arm\", [0, 0, 0], around=frame([0, 10, 5]), angle=0);\nloads(\"s\", lasting=\"sustained\", state=\"open\") {{ fix(\"Arm\", in=[[-1, -1, -1], [1, 21, 11]]); force(\"Arm\", [0, 0, -20], in=[[90, 0, -40], [100, 40, 40]]); }}\n"
    );
    let is_cached = |text: &str| {
        let f = d.write("k.reopenscad", text);
        cached(&fake(&["check", &f, "--json"], "safety=3:0.1"))
    };
    assert!(!is_cached(&base) && is_cached(&base));
    for (from, to) in [
        ("top=4, bottom=2", "top=2, bottom=4"),
        ("print=[90, 0, 0]", "print=[270, 0, 0]"),
        ("print=[90, 0, 0]", "print=[90, 0, 45]"),
        ("angle=0", "angle=0.001"),
        ("\"sustained\"", "\"cyclic\""),
        ("[100, 20, 10])", "[100, 20, 10.01])"),
        ("\"PETG\", ", "\"PETG\", S_z=22, "),
        ("$grid = 0.5", "$grid = 0.4"),
    ] {
        assert!(base.contains(from), "{from}");
        let seen = is_cached(&base.replace(from, to));
        // turned about the build direction the layers lie the same way: the same answer
        assert_eq!(seen, to == "print=[90, 0, 45]", "{from} -> {to}");
    }
    assert!(is_cached(&format!("$safety = 2.5;\n{base}")), "the factor is not part of the solve");
}

// ---------- 15, 16, 17: what is printed ----------

#[test]
fn a_band_belongs_to_the_expression_that_has_it() {
    let d = Dir::new("rev-band");
    let f = d.write("b.reopenscad", &design(&setup("s", ""), &["#R.z > 19", "norm(#R) > 19"]));
    let o = fake(&["measure", &f, D, "1.6", &format!("2 * {D}"), R, &format!("{R}.z"), "volume(\"Arm\")", "--json"], "deflection=1.6:0.1");
    let j = json(&o);
    let v = j.get("values").unwrap().as_arr().unwrap();
    let ends = |i: usize| (v[i].get("low").map(|x| x.to_string()), v[i].get("high").map(|x| x.to_string()));
    let near = |x: Option<String>, want: f64| (x.unwrap().parse::<f64>().unwrap() - want).abs() < 1e-9;
    assert!(near(ends(0).0, 1.5) && near(ends(0).1, 1.7), "{}", o.show());
    assert_eq!(ends(1), (None, None), "a number that was typed in has no band");
    assert!(near(ends(2).0, 3.0) && near(ends(2).1, 3.4), "{}", o.show());
    let low = v[3].get("low").unwrap().as_arr().expect("one end per component");
    assert!(low.len() == 3 && (low[2].as_f64().unwrap() - 19.9).abs() < 1e-9, "{}", o.show());
    assert!(near(ends(4).0, 19.9) && ends(5) == (None, None), "{}", o.show());
    let t = fake(&["measure", &f, D, "1.6"], "deflection=1.6:0.1");
    assert!(t.stdout.contains("\n1.6 = 1.6\n"), "{}", t.show());
    // a measurement file too
    d.write("b.measure.reopenscad", &format!("row(\"a\", sag={D}, typed=1.6, twice=2 * {D});"));
    let t = fake(&["measure", &f], "deflection=1.6:0.1");
    let l = t.stdout.lines().find(|l| l.starts_with("a ")).unwrap();
    assert!(l.matches('±').count() == 2 && l.contains("3.2"), "{}", t.show());
    // checks give vectors as vectors
    let j = json(&fake(&["check", &f, "--json"], "deflection=1.6:0.1"));
    let c = &j.get("checks").unwrap().as_arr().unwrap()[0];
    for k in ["value", "low", "high"] {
        assert_eq!(c.get(k).unwrap().as_arr().map(|a| a.len()), Some(3), "{k} in {c}");
    }
}

#[test]
fn the_factor_is_the_one_asked_for_and_is_always_printed() {
    let d = Dir::new("rev-factor");
    let two = format!("{}{}", setup("s", ""), setup("t", "").replace("-20]", "-21]"));
    let f = d.write("f.reopenscad", &design(&two, &["#S <= 50", "min([for (s = [\"s\", \"t\"]) safety(\"Arm\", setup=s)]) >= 1.5", "#S / 2 >= 1.25", "2.5 < #S && #D < 2", "#S >= 2 ? true : false"]));
    let j = json(&fake(&["check", &f, "--json"], "safety=5:0.5 deflection=1:0.1"));
    let factors: Vec<Option<f64>> = j.get("checks").unwrap().as_arr().unwrap()[..5].iter().map(|c| c.get("factor").unwrap().as_f64()).collect();
    assert_eq!(factors, [None, Some(1.5), Some(2.5), Some(2.5), Some(2.0)]);
    // without --all as well
    let plain = d.write("p.reopenscad", &design(&setup("s", ""), &["#S >= 2"]));
    let o = fake(&["check", &plain], "safety=5:0.5");
    let note = o.stdout.lines().find(|l| l.contains("  note  ") && l.contains("factor")).unwrap_or_else(|| panic!("{}", o.show()));
    assert!(note.contains("factor 2") && note.contains("5.0 ± 0.5") && note.contains("sustained"), "{note}");
}

#[test]
fn info_shows_every_number_of_the_print() {
    let d = Dir::new("rev-info");
    let f = d.write("i.reopenscad", &format!("{WALL}part(\"Arm\", material=material(\"PETG\", infill=40, walls=3, line=0.6, top=5)) cube([100, 20, 10]);\n"));
    let o = run(&["info", &f]);
    for t in ["0.6 mm lines", "5 top", "bottom 0.8 mm", "gyroid"] {
        assert!(o.stdout.contains(t), "{t}: {}", o.show());
    }
}

/// `print=` and the turn of a state follow each other in the right order: the same bar, held
/// and pushed the same way, drawn turned instead of turned by a state.
#[test]
fn layers_follow_the_print_pose_and_the_state() {
    let d = Dir::new("rev-turn");
    let tail = "fix(\"Bar\", in=[[-12, 0, 0], [0, 0, 8]]); force(\"Bar\", [0, 0, -4], in=[[-12, 60, 0], [0, 60, 8]]); }\n";
    let mat = "$grid = 2;\n$material = material(\"PETG\", infill=20, walls=2, top=9, bottom=1);\n";
    let turned = d.write("a.reopenscad", &format!("{mat}part(\"Bar\", print=[0, 90, 0]) cube([60, 12, 8]);\nstate(\"t\") move(\"Bar\", [0, 0, 0], around=frame([0, 0, 0]), angle=90);\nloads(\"s\", lasting=\"short\", state=\"t\") {{ {tail}"));
    let drawn = |print: &str| d.write("b.reopenscad", &format!("{mat}part(\"Bar\", print={print}) translate([-12, 0, 0]) cube([12, 60, 8]);\nloads(\"s\", lasting=\"short\") {{ {tail}"));
    let read = |f: &str| -> Vec<f64> {
        let o = run(&["measure", f, "safety(\"Bar\", setup=\"s\")", "deflection(\"Bar\", setup=\"s\")", "--json"]);
        json(&o).get("values").unwrap_or_else(|| panic!("{}", o.show())).as_arr().unwrap().iter().map(|v| v.get("value").unwrap().as_f64().unwrap_or_else(|| panic!("{}", o.show()))).collect()
    };
    let (a, b, wrong) = (read(&turned), read(&drawn("[-90, 0, 0]")), read(&drawn("[0, 90, 0]")));
    assert!((a[0] / b[0] - 1.0).abs() < 0.01 && (a[1] / b[1] - 1.0).abs() < 0.01, "{a:?} against {b:?}");
    assert!((a[0] / wrong[0] - 1.0).abs() > 0.05, "the other order gives another answer: {a:?} {wrong:?}");
}
