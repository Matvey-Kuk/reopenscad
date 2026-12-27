//! What a user trial and the leftovers list asked for: scans in part measurements, pieces in
//! `render --print`, both sides of a check in `render --at`, one plate layout, cached splits,
//! per-check times, separate bodies, overhang patches, and diagnostics said once.

mod common;
use common::*;
use reopenscad::json::Json;

fn json(o: &Out) -> Json {
    Json::parse(&o.stdout).unwrap_or_else(|e| panic!("{e}: {}", o.show()))
}

fn num(j: &Json, key: &str) -> f64 {
    j.get(key).and_then(|x| x.as_f64()).unwrap_or_else(|| panic!("no number `{key}` in {j}"))
}

/// An open box, outside faces only, as an ASCII STL: a scan of a block 20 x 20 x 10 without
/// its top.
fn open_box() -> String {
    let c = |x: f64, y: f64, z: f64| format!("vertex {x} {y} {z}\n");
    let mut s = String::from("solid scan\n");
    let mut quad = |a: [f64; 3], b: [f64; 3], cc: [f64; 3], d: [f64; 3]| {
        for t in [[a, b, cc], [a, cc, d]] {
            s.push_str("facet normal 0 0 0\nouter loop\n");
            for v in t {
                s.push_str(&c(v[0], v[1], v[2]));
            }
            s.push_str("endloop\nendfacet\n");
        }
    };
    quad([0.0, 0.0, 0.0], [0.0, 20.0, 0.0], [20.0, 20.0, 0.0], [20.0, 0.0, 0.0]);
    quad([0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 0.0, 10.0], [0.0, 0.0, 10.0]);
    quad([20.0, 0.0, 0.0], [20.0, 20.0, 0.0], [20.0, 20.0, 10.0], [20.0, 0.0, 10.0]);
    quad([20.0, 20.0, 0.0], [0.0, 20.0, 0.0], [0.0, 20.0, 10.0], [20.0, 20.0, 10.0]);
    quad([0.0, 20.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 10.0], [0.0, 20.0, 10.0]);
    s.push_str("endsolid scan\n");
    s
}

#[test]
fn a_scan_part_answers_gap_and_blocks_travel_but_is_not_a_solid() {
    let d = Dir::new("trial-scan");
    d.write("s.stl", &open_box());
    let f = d.write("s.reopenscad", "raw = scan(\"s.stl\");\npart(\"Scan\", ref=true) show(raw);\npart(\"Peg\") translate([5, 5, 14]) cube([4, 4, 6]);\n");
    let o = run(&["measure", &f, "gap(\"Peg\", \"Scan\")", "travel(\"Peg\", [30, 0, -20])", "travel(\"Peg\", [0, 0, 30])"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let lines: Vec<&str> = o.stdout.lines().collect();
    // the peg hangs above the open box: 5 mm in from the rim and 4 mm over it. Going sideways
    // and down, it meets the far wall of the scan.
    assert_eq!(lines[0], "gap(\"Peg\", \"Scan\") = 6.4031 at [5.0, 5.0, 14.0] (Peg) / [5.0, 0.0, 10.0] (Scan)", "{}", o.show());
    assert!(lines[1].ends_with("(Peg against Scan)"), "the place where it meets the scan: {}", o.show());
    let reached: f64 = lines[1].rsplit(" = ").next().unwrap().split(" at ").next().unwrap().parse().unwrap();
    let whole = (30.0f64 * 30.0 + 20.0 * 20.0).sqrt();
    assert!(reached > 4.0 && reached < whole - 1.0, "the scan's wall stops the peg: {}", o.show());
    assert_eq!(lines[2], "travel(\"Peg\", [0, 0, 30]) = 30", "{}", o.show());
    // what needs a solid is unknown, with the reason
    for (expr, word) in [("volume(\"Scan\")", "volume"), ("overlap(\"Peg\", \"Scan\")", "inside"), ("thickness(\"Scan\")", "walls"), ("travel(\"Scan\", [0, 0, 5])", "cannot be the part that moves")] {
        let o = run(&["measure", &f, expr]);
        assert!(o.stdout.contains("unknown") && o.stdout.contains("a scan is not a solid") && o.stdout.contains(word), "{expr}: {}", o.show());
    }
    // in a check it is unknown, never a pass
    let g = d.write("c.reopenscad", "raw = scan(\"s.stl\");\npart(\"Scan\", ref=true) show(raw);\npart(\"Peg\") translate([5, 5, 14]) cube([4, 4, 6]);\ncheck(volume(\"Scan\") > 0, \"has volume\");\ncheck(gap(\"Peg\", \"Scan\") >= 3, \"clear\");\n");
    let o = run(&["check", &g]);
    assert_eq!(o.code, 1, "{}", o.show());
    assert_eq!(o.answer(), "FAIL  2 parts, 1 of 2 checks passed", "{}", o.show());
    assert!(o.stdout.contains("  unknown  has volume: \"Scan\" is a scan, and a scan is not a solid"), "{}", o.show());
}

const SPLIT: &str = "part(\"Body\") difference() { cube([120, 80, 60]); translate([8, 8, 8]) cube([104, 64, 60]); }\npart(\"Lid\", print=[180, 0, 0]) translate([0, 0, 62]) cube([120, 80, 4]);\nsplit(\"Body\", at=frame([60, 0, 0], [0, 90, 0]), pins=2, fit=0.2);\ncheck(gap(\"Lid\", \"Body\") >= 1, \"lid clears body\");\n";

#[test]
fn print_pose_shows_pieces_on_the_plate_that_export_writes() {
    let d = Dir::new("trial-print");
    let f = d.write("b.reopenscad", SPLIT);
    let o = run(&["render", &f, "--print", "-o", &d.path("p.png"), "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let j = json(&o);
    let names: Vec<&str> = j.get("items").unwrap().as_arr().unwrap().iter().map(|i| i.get("name").unwrap().as_str().unwrap()).collect();
    assert_eq!(names, ["Body 1", "Body 2", "Lid"], "the pieces, not the whole body");
    let b = j.get("bounds").unwrap();
    let v = |k: &str| -> Vec<f64> { b.get(k).unwrap().as_arr().unwrap().iter().map(|x| x.as_f64().unwrap()).collect() };
    let (lo, hi) = (v("min"), v("max"));
    assert!(lo[2].abs() < 1e-9, "everything stands on the bed: {lo:?}");
    // the plate in the picture is the plate in the file
    let e = run(&["export", &f, "-o", &d.path("b.3mf"), "--force", "--json"]);
    assert_eq!(e.code, 0, "{}", e.show());
    let size: Vec<f64> = json(&e).get("written").unwrap().as_arr().unwrap()[0].get("size").unwrap().as_arr().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
    assert!((hi[0] - lo[0] - size[0]).abs() < 1e-6 && (hi[1] - lo[1] - size[1]).abs() < 1e-6 && (hi[2] - size[2]).abs() < 1e-6, "render {lo:?}..{hi:?}, export {size:?}");
    // one piece alone, by its name
    let o = run(&["render", &f, "--print", "--part", "Body 2", "-o", &d.path("one.png"), "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(json(&o).get("items").unwrap().as_arr().unwrap().len(), 1);
}

#[test]
fn at_marks_both_sides_of_a_gap_with_the_part_names() {
    let d = Dir::new("trial-at");
    let f = d.write("b.reopenscad", SPLIT);
    let o = run(&["render", &f, "--at", "lid clears body", "-o", &d.path("at.png"), "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let j = json(&o);
    let at = j.get("at").unwrap();
    let pts = at.get("points").unwrap().as_arr().unwrap();
    assert_eq!(pts.len(), 2, "{at}");
    let z = |p: &Json| p.as_arr().unwrap()[2].as_f64().unwrap();
    assert_eq!((z(&pts[0]), z(&pts[1])), (62.0, 60.0), "the lid's side, then the body's: {at}");
    let marks = at.get("marks").unwrap().as_arr().unwrap();
    assert_eq!(marks.iter().map(|m| m.get("part").unwrap().as_str().unwrap()).collect::<Vec<_>>(), ["Lid", "Body"]);
    assert!(j.get("shows").unwrap().as_str().unwrap().contains("framed on check \"lid clears body\": PASS gap 2 >= 1"), "{j}");
    assert!(!o.stdout.contains("reports no place"), "{}", o.show());
}

#[test]
fn a_split_is_cut_once_and_then_read_from_the_cache() {
    let d = Dir::new("trial-split-cache");
    let f = d.write("b.reopenscad", SPLIT);
    let first = run(&["check", &f, "--timings"]);
    assert_eq!(first.code, 0, "{}", first.show());
    assert!(first.stderr.lines().any(|l| l.trim_start().starts_with("split ")), "the first run cuts: {}", first.stderr);
    let again = run(&["check", &f, "--timings"]);
    assert_eq!(again.answer(), first.answer());
    assert!(!again.stderr.lines().any(|l| l.trim_start().starts_with("split ")), "the second run does not cut again: {}", again.stderr);
    // the pieces are the same ones
    let cold = Dir::new("trial-split-cold");
    let (a, b) = (run(&["info", &f]), run(&["info", &cold.write("b.reopenscad", SPLIT)]));
    assert_eq!(a.stdout, b.stdout);
    assert!(a.stdout.contains("Body 1  piece: 62.35 × 80.0 × 60.0 mm, 2 pegs") && a.stdout.contains("Body 2  piece: 60.0 × 80.0 × 60.0 mm, 2 holes"), "{}", a.show());
    // and `info` on the cached design answers at once
    let t = std::time::Instant::now();
    assert_eq!(run(&["info", &f]).code, 0);
    assert!(t.elapsed().as_secs_f64() < 1.0, "info took {:?}", t.elapsed());
    // a different cut is a different key
    let g = d.write("b.reopenscad", &SPLIT.replace("frame([60, 0, 0]", "frame([50, 0, 0]"));
    let o = run(&["info", &g]);
    assert!(o.stdout.contains("Body 2  piece: 70.0 × 80.0 × 60.0 mm"), "{}", o.show());
}

#[test]
fn timings_name_the_slowest_checks() {
    let d = Dir::new("trial-timings");
    let f = d.write("t.reopenscad", "$fe = 0.02;\npart(\"A\") sphere(d=40);\npart(\"B\") translate([50, 0, 0]) sphere(d=40);\ncheck(gap(\"A\", \"B\") >= 5, \"apart\");\ncheck(thickness(\"A\") > 1, \"solid enough\");\ncheck(1 < 2, \"trivial\");\n");
    let o = run(&["check", &f, "--timings"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let at = o.stderr.lines().position(|l| l.starts_with("slowest checks (")).unwrap_or_else(|| panic!("{}", o.stderr));
    let listed: Vec<&str> = o.stderr.lines().skip(at + 1).take_while(|l| l.contains(" s  ")).collect();
    assert!(!listed.is_empty() && listed.iter().all(|l| l.contains("t.reopenscad:")), "{}", o.stderr);
    assert!(listed.iter().any(|l| l.contains("solid enough")), "{}", o.stderr);
    // slowest first
    let secs: Vec<f64> = listed.iter().map(|l| l.split_whitespace().next().unwrap().parse().unwrap()).collect();
    assert!(secs.windows(2).all(|w| w[0] >= w[1]), "{secs:?}");
    // and each check carries its time in JSON
    let j = json(&run(&["check", &f, "--json"]));
    assert!(j.get("checks").unwrap().as_arr().unwrap().iter().all(|c| num(c, "seconds") >= 0.0));
}

#[test]
fn a_part_of_separate_bodies_is_noted() {
    let d = Dir::new("trial-bodies");
    let f = d.write("l.reopenscad", "part(\"Lid\") { cube([20, 20, 2]); translate([30, 0, 0]) cube(3); }\npart(\"One\") translate([0, 40, 0]) cube(5);\n");
    let o = run(&["check", &f]);
    assert_eq!(o.code, 0, "a note, not a failure: {}", o.show());
    assert!(o.stdout.contains("  note  part \"Lid\" is 2 separate bodies (800, 27 mm³)") && o.stdout.contains("l.reopenscad:1"), "{}", o.show());
    assert!(!o.stdout.contains("\"One\""), "{}", o.show());
    let i = run(&["info", &f]);
    assert!(i.stdout.contains("2 separate bodies (800, 27 mm³)"), "{}", i.show());
    let j = json(&run(&["check", &f, "--json"]));
    let parts = j.get("parts").unwrap().as_arr().unwrap();
    assert_eq!((num(&parts[0], "bodies"), num(&parts[1], "bodies")), (2.0, 1.0));
}

#[test]
fn a_failing_overhang_check_lists_its_worst_patches() {
    let d = Dir::new("trial-overhang");
    // a table: a top on four legs of different sizes leaves one big ceiling; two shelves add two more
    let f = d.write(
        "t.reopenscad",
        "part(\"T\") union() { cube([10, 10, 30]); translate([0, 0, 28]) cube([40, 10, 2]); translate([-6, 0, 10]) cube([6, 10, 2]); translate([0, -3, 18]) cube([10, 3, 2]); }\ncheck(overhang(\"T\") <= 10, \"prints without support\");\n",
    );
    let o = run(&["check", &f]);
    assert_eq!(o.code, 1, "{}", o.show());
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert!(lines[1].starts_with("  fail  prints without support: overhang 390 > 10"), "{}", o.show());
    let patches: Vec<&str> = lines.iter().filter(|l| l.trim_start().starts_with("overhang ") && l.contains("mm²")).cloned().collect();
    assert_eq!(patches.len(), 3, "{}", o.show());
    assert!(patches[0].contains("overhang 300 mm², 90° from vertical, 28 mm above the bed at [25.0, 5.0, 28.0]"), "{}", o.show());
    assert!(patches[1].contains("overhang 60 mm²") && patches[2].contains("overhang 30 mm²"), "largest first: {}", o.show());
}

#[test]
fn diagnostics_are_said_once_per_run() {
    let d = Dir::new("trial-once");
    let f = d.write("a.reopenscad", "echo(\"a long line about the design\");\npart(\"A\") cube(10);\npart(\"B\") translate([20, 0, 0]) cube(10);\n");
    // both sides of compare evaluate the same design
    let o = run(&["compare", &format!("{f}#A"), &format!("{f}#B")]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(o.stderr.matches("a long line about the design").count(), 1, "{}", o.show());
    assert!(!o.stdout.contains("a long line"), "{}", o.show());
    // measure: the design's echo once, on stderr, whatever is measured
    let o = run(&["measure", &f, "volume(\"A\")", "volume(\"B\")"]);
    assert_eq!((o.stderr.matches("a long line about the design").count(), o.stdout.lines().count()), (1, 2), "{}", o.show());
}

#[test]
fn a_measurement_table_defines_its_difference_and_says_each_reason_once() {
    let d = Dir::new("trial-rows");
    let f = d.write("m.reopenscad", "part(\"A\") cube(10);\n");
    d.write(
        "m.measure.reopenscad",
        "row(\"plain\", scan=9.5, model=10);\nrow(\"with extras\", scan=9.5, rms=0.02, model=10, coverage=0.9);\nrow(\"two others\", before=4, after=6);\nrow(\"three others\", a=1, b=2, c=3);\nmiss = ray(\"A\", from=[50, 50, 50], dir=[0, 0, -1]);\nfor (k = [0:2]) row(str(\"miss \", k), scan=miss[0].z, model=miss[0].z, rms=miss[0].z);\n",
    );
    let o = run(&["measure", &f]);
    assert_eq!(o.code, 1, "an unknown value: {}", o.show());
    let row = |name: &str| -> Vec<String> { o.stdout.lines().find(|l| l.starts_with(name)).unwrap_or_else(|| panic!("no row {name}\n{}", o.show()))[name.len()..].split_whitespace().map(|s| s.to_string()).collect() };
    let header: Vec<&str> = o.stdout.lines().next().unwrap().split_whitespace().collect();
    assert_eq!(header, ["scan", "model", "rms", "coverage", "before", "after", "a", "b", "c", "difference"]);
    // model minus scan, whatever else the row holds
    assert_eq!(row("plain").last().unwrap(), "+0.5");
    assert_eq!(row("with extras").last().unwrap(), "+0.5");
    // two cells under other names: second minus first; three: none
    assert_eq!(row("two others").last().unwrap(), "+2");
    assert_eq!(row("three others").last().unwrap(), "-");
    // nine unknown cells, one reason, said once with the rows and columns it explains
    assert_eq!(row("miss 0")[..3], ["unknown", "unknown", "unknown"]);
    let reasons: Vec<&str> = o.stdout.lines().filter(|l| l.starts_with("  unknown  ")).collect();
    assert_eq!(reasons.len(), 1, "{}", o.show());
    let places: Vec<&str> = o.stdout.lines().filter(|l| l.starts_with("           in ")).collect();
    assert_eq!(places, ["           in miss 0 (scan, model, rms)", "           in miss 1 (scan, model, rms)", "           in miss 2 (scan, model, rms)"], "{}", o.show());
    // the same definition in JSON
    let j = json(&run(&["measure", &f, "--json"]));
    let rows = j.get("rows").unwrap().as_arr().unwrap();
    assert_eq!((num(&rows[1], "difference"), num(&rows[2], "difference")), (0.5, 2.0));
    assert!(matches!(rows[3].get("difference").unwrap(), Json::Null));
}

#[test]
fn check_lists_everything_on_request_and_takes_extra_statements() {
    let d = Dir::new("trial-all");
    let f = d.write("c.reopenscad", "wall = 2;\nmodule lid() cube([20, 20, wall]);\npart(\"Case\") difference() { cube([20, 20, 10]); translate([wall, wall, wall]) cube([16, 16, 10]); }\npart(\"Lid\") translate([0, 0, 11]) lid();\ncheck(thickness(\"Case\") >= 1.6, \"walls are printable\");\ncheck(gap(\"Lid\", \"Case\") >= 0.5, \"lid floats\");\n");
    // a pass is one line
    let o = run(&["check", &f]);
    assert_eq!((o.code, o.stdout.lines().count()), (0, 1), "{}", o.show());
    // --all: every check with its measured value and limit
    for flag in ["--all", "--verbose"] {
        let o = run(&["check", &f, flag]);
        assert_eq!(o.code, 0, "{}", o.show());
        let lines: Vec<&str> = o.stdout.lines().collect();
        assert_eq!(lines.len(), 3, "{}", o.show());
        assert!(lines[1].starts_with("  pass  walls are printable: thickness 2 >= 1.6 at [") && lines[1].ends_with("c.reopenscad:5"), "{}", o.show());
        assert!(lines[2].starts_with("  pass  lid floats: gap 1 >= 0.5 at [") && lines[2].contains("(Lid)") && lines[2].contains("(Case)"), "{}", o.show());
    }
    // --expr replaces the file's parts, so a check given there cannot see them; --also can
    let extra = "check(gap(\"Lid\", \"Case\") >= 3, \"a wider gap\");";
    let o = run(&["check", &f, "--expr", extra]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("there is no part"), "{}", o.show());
    let o = run(&["check", &f, "--also", extra]);
    assert_eq!(o.code, 1, "{}", o.show());
    assert_eq!(o.answer(), "FAIL  2 parts, 2 of 3 checks passed", "{}", o.show());
    assert!(o.stdout.contains("  fail  a wider gap: gap 1 < 3 at "), "{}", o.show());
    // the file itself is untouched, and the two flags do not mix
    assert_eq!(run(&["check", &f]).code, 0);
    assert_eq!(run(&["check", &f, "--also", extra, "--expr", "lid();"]).code, 3);
    let help = run(&["check", "--help"]).stdout;
    assert!(help.contains("--also") && help.contains("--all") && help.contains("cannot see the file's parts"), "{help}");
    // measure says where, as a check does
    let o = run(&["measure", &f, "thickness(\"Case\")", "gap(\"Lid\", \"Case\")", "volume(\"Lid\")"]);
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert!(lines[0].starts_with("thickness(\"Case\") = 2 at ["), "{}", o.show());
    assert!(lines[1].starts_with("gap(\"Lid\", \"Case\") = 1 at [") && lines[1].ends_with("(Case)"), "{}", o.show());
    assert_eq!(lines[2], "volume(\"Lid\") = 800", "{}", o.show());
}

#[test]
fn scan_says_how_to_compare_a_posed_scan() {
    let d = Dir::new("trial-scan-use");
    let p = d.write("s.stl", &open_box());
    let o = run(&["scan", &p]);
    assert_eq!(o.code, 0, "{}", o.show());
    let lines: Vec<&str> = o.stdout.lines().collect();
    let at = lines.iter().position(|l| l.starts_with("  use       part(\"Scan\", ref=true) show(scan(\"s.stl\"")).unwrap_or_else(|| panic!("{}", o.show()));
    assert!(lines[at + 1].starts_with("  compare   ") && lines[at + 1].contains("DESIGN#Scan") && lines[at + 1].contains("own coordinates"), "{}", o.show());
}

#[test]
fn deviation_beyond_gives_the_share_of_the_scan_that_is_off() {
    let d = Dir::new("trial-beyond");
    d.write("s.stl", &open_box());
    // the model is the scanned block, 1 mm short on +x: that wall of the scan is 1 mm off
    let f = d.write("b.reopenscad", "raw = scan(\"s.stl\");\npart(\"Scan\", ref=true) show(raw);\npart(\"Model\") cube([19, 20, 10]);\n");
    let o = run(&["measure", &f, "deviation(\"Model\", raw, beyond=0.5).share", "deviation(\"Model\", raw, beyond=[0.5, 2]).share", "deviation(\"Model\", raw, beyond=0.5).value == deviation(\"Model\", raw)"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let lines: Vec<&str> = o.stdout.lines().collect();
    // the +x wall (200 mm2) and the strip of floor next to it, of 1200 mm2 of scan
    let share: f64 = lines[0].rsplit(" = ").next().unwrap().split(" at ").next().unwrap().parse().unwrap();
    assert!(share > 0.16 && share < 0.2, "{}", o.show());
    assert!(lines[1].contains(" = [0.") && lines[1].ends_with(", 0]"), "{}", o.show());
    assert!(lines[2].ends_with(" = true"), "{}", o.show());
}

/// Runs the binary with one of its output streams closed before it writes a byte, as
/// `reopenscad ... | head -1` does once `head` has gone.
fn run_with_closed(args: &[&str], close_stdout: bool, close_stderr: bool) -> (i32, String, String) {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut child = Command::new(bin()).args(args).env("XDG_CACHE_HOME", no_viewer()).stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null()).spawn().unwrap();
    let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let (mut out_text, mut err_text) = (String::new(), String::new());
    if close_stdout {
        drop(out);
    } else {
        out.read_to_string(&mut out_text).unwrap();
    }
    if close_stderr {
        drop(err);
    } else {
        err.read_to_string(&mut err_text).unwrap();
    }
    (child.wait().unwrap().code().unwrap_or(-1), out_text, err_text)
}

#[test]
fn a_reader_that_closes_early_does_not_break_the_command() {
    let d = Dir::new("trial-pipe");
    let f = d.write("p.reopenscad", "echo(\"said on stderr\");\npart(\"A\") cube(10);\npart(\"B\") translate([5, 0, 0]) cube(10);\ncheck(volume(\"A\") > 2000, \"too small\");\n");
    // stdout closed: no panic, and the exit code is the command's own
    for (args, code) in [(vec!["check", f.as_str()], 1), (vec!["check", f.as_str(), "--json"], 1), (vec!["info", f.as_str()], 0), (vec!["measure", f.as_str(), "volume(\"A\")"], 0), (vec!["guide", "reference"], 0), (vec!["--help"], 0)] {
        let (got, _, err) = run_with_closed(&args, true, false);
        assert!(!err.contains("panicked") && !err.contains("Broken pipe") && !err.contains("internal error"), "{args:?}: {err}");
        assert_eq!(got, code, "{args:?}: {err}");
    }
    // stderr closed: the answer still arrives on stdout
    let (got, out, _) = run_with_closed(&["check", &f, "--timings"], false, true);
    assert_eq!(got, 1);
    assert!(out.starts_with("FAIL  2 parts, 0 of 1 check passed") && !out.contains("internal error"), "{out}");
    // both closed
    assert_eq!(run_with_closed(&["check", &f, "--timings"], true, true).0, 1);
    // and through a real pipe into a reader that takes one line
    let o = std::process::Command::new("sh").arg("-c").arg(format!("REOPENSCAD_NO_UPDATE_CHECK=1 '{}' guide reference | head -1", bin())).env("XDG_CACHE_HOME", no_viewer()).output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stderr).is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).lines().count(), 1);
}
