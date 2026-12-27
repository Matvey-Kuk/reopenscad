//! What the second trial of the tool by a fresh agent turned up (a large split enclosure, a
//! clamp): each case here failed, was silent or was missing then.

mod common;
use common::*;

/// Export every part of a design as STL and as one 3MF, then import each file again: the
/// build runs the test `import` runs, so what is written reads back.
fn exports_read_back(d: &Dir, name: &str, text: &str, parts: &[&str]) {
    let f = d.write(&format!("{name}.reopenscad"), text);
    let o = run(&["export", &f, "-o", &d.path(&format!("{name}.stl")), "--force"]);
    assert_eq!(o.code, 0, "{name}: {}", o.show());
    let o = run(&["export", &f, "-o", &d.path(&format!("{name}.3mf")), "--force"]);
    assert_eq!(o.code, 0, "{name}: {}", o.show());
    let mut files: Vec<String> = if parts.len() == 1 { vec![format!("{name}.stl")] } else { parts.iter().map(|p| format!("{name}-{}.stl", p.replace(' ', "_"))).collect() };
    files.push(format!("{name}.3mf"));
    for file in files {
        assert!(d.exists(&file), "{name}: {file} was not written");
        let again = d.write("again.reopenscad", &format!("import(\"{file}\");\n"));
        let o = run(&["check", &again]);
        assert_eq!(o.code, 0, "{file} does not read back: {}", o.show());
    }
}

#[test]
fn what_export_writes_reads_back() {
    let d = Dir::new("reimport");
    exports_read_back(&d, "case", EXAMPLE, &["Case", "Lid"]);
    exports_read_back(&d, "round", "part(\"Knob\") difference() { union() { cylinder(h=10, d=30); translate([0, 0, 10]) sphere(d=20); } cylinder(h=40, d=6, center=true); }\npart(\"Ring\") translate([50, 0, 0]) tube(h=5, d=30, wall=3);\n", &["Knob", "Ring"]);
    exports_read_back(&d, "halves", "part(\"Body\") difference() { cube([120, 40, 30]); translate([6, 6, 6]) cube([108, 28, 30]); }\nsplit(\"Body\", at=frame([60, 0, 0], [0, 90, 0]));\n", &["Body 1", "Body 2"]);
}

/// The enclosure's post inside a box: the kernel once gave a surface that passed through
/// itself, and export wrote it. Booleans now refuse to return such a surface, so either the
/// part builds and every file written from it passes the full test `import` runs, or the
/// build stops and says so; a bad file is never written.
#[test]
fn a_part_that_passes_through_itself_is_never_written() {
    let d = Dir::new("min2");
    let text = "part(\"Body\") {\n  difference() { cube([30, 30, 70.4]); translate([2.4, 2.4, 2.4]) cube([25.2, 25.2, 70.4]); }\n  translate([6.4, 23.6, 70.4 - (70.4 - 2.4)]) cylinder(h=68, d=9);\n}\n";
    let f = d.write("min2.reopenscad", text);
    let o = run(&["check", &f]);
    if o.code == 0 {
        exports_read_back(&d, "min2", text, &["Body"]);
    } else {
        assert!(o.code == 2 && o.first().starts_with("ERROR  did not build") && o.stdout.contains("  error  "), "{}", o.show());
        for out in ["min2.stl", "min2.3mf", "min2.glb", "min2.step"] {
            let o = run(&["export", &f, "-o", &d.path(out), "--force"]);
            assert!(o.code == 2 && !d.exists(out), "{out}: {}", o.show());
        }
    }
    // a shape that brings a crossing in from outside the booleans is stopped where it is made:
    // two tetrahedra pushed into each other, written as one closed polyhedron
    let crossed = d.write("crossed.reopenscad", "p = [[0, 0, 0], [10, 0, 0], [0, 10, 0], [0, 0, 10]];\nq = [for (v = p) v + [2, 2, 2]];\npart(\"X\") union() { polyhedron(points=concat(p, q), faces=[[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2], [4, 6, 5], [4, 5, 7], [5, 6, 7], [4, 7, 6]]); translate([50, 0, 0]) cube(5); }\n");
    let o = run(&["check", &crossed]);
    assert!(o.code == 2 && o.stdout.contains("polyhedron: the surface passes through itself, so it is not a solid: the faces at [") && o.stdout.contains("crossed.reopenscad:3"), "{}", o.show());
    for out in ["crossed.stl", "crossed.3mf"] {
        let o = run(&["export", &crossed, "-o", &d.path(out), "--force"]);
        assert!(o.code == 2 && !d.exists(out), "{out}: {}", o.show());
    }
}

const SPLIT: &str = "part(\"Box\") difference() { cube([300, 60, 30]); translate([6, 6, 6]) cube([288, 48, 30]); }\npart(\"Foot\", ref=true) translate([0, 0, -5]) cube([10, 10, 5]);\nsplit(\"Box\", at=frame([150, 0, 0], [0, 90, 0]), pins=2);\n";

#[test]
fn a_piece_of_a_split_part_is_named_like_a_part() {
    let d = Dir::new("piece-names");
    let f = d.write("box.reopenscad", &format!("{SPLIT}check(len(bodies(\"Box 1\")) == 1, \"piece is one body\");\ncheck(thickness(\"Box 2\") >= 1, \"piece wall\");\ncheck(volume(\"Box 1\") + volume(\"Box 2\") < volume(\"Box\") + 100, \"pieces make the part\");\ncheck(gap(\"Box 1\", \"Foot\") == 0, \"piece against a part\");\ncheck(travel(\"Box 1\", [-20, 0, 0]) >= 20, \"a piece is not stopped by its own part\");\n"));
    let o = run(&["check", &f, "--all"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.first().starts_with("PASS  2 parts, 5 of 5 checks passed"), "the pieces are not more parts: {}", o.show());
    // --part and FILE#NAME on every command that takes them
    let o = run(&["check", &f, "--part", "Box 1"]);
    assert!(o.code == 0 && o.stdout.contains("  part  Box 1: "), "{}", o.show());
    let o = run(&["check", &format!("{f}#Box 2")]);
    assert!(o.code == 0 && o.stdout.contains("  part  Box 2: 150.0 × 60.0 × 30.0 mm"), "{}", o.show());
    let o = run(&["info", &f, "--part", "Box 1"]);
    assert!(o.code == 0 && o.stdout.contains("Box 1  piece: ") && o.stdout.contains("Box 2  piece: "), "{}", o.show());
    let o = run(&["measure", &f, "bounds(\"Box 2\")[0].x", "overhang(\"Box 2\")"]);
    assert!(o.code == 0 && o.stdout.starts_with("bounds(\"Box 2\")[0].x = 150\n"), "{}", o.show());
    for (args, png) in [(vec!["render".to_string(), format!("{f}#Box 1")], "a.png"), (vec!["render".to_string(), f.clone(), "--part".to_string(), "Box 2".to_string()], "b.png")] {
        let mut args: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        let out = d.path(png);
        args.extend(["-o", &out]);
        let o = run(&args);
        assert!(o.code == 0 && d.exists(png), "{}", o.show());
    }
    let o = run(&["export", &f, "--part", "Box 2", "-o", &d.path("two.stl")]);
    assert!(o.code == 0 && o.first().contains("binary STL, Box 2, "), "{}", o.show());
    let o = run(&["compare", &format!("{f}#Box 1"), &format!("{f}#Box 2")]);
    assert!(o.code != 3, "{}", o.show());
    // a name that is neither is still a mistake, and the hint knows the pieces
    let o = run(&["check", &f, "--part", "Box 3"]);
    assert!(o.code == 3 && o.stderr.contains("the design has no part \"Box 3\"; did you mean `Box 1`?"), "{}", o.show());
}

#[test]
fn a_piece_gets_the_print_pose_with_the_least_overhang() {
    let d = Dir::new("piece-pose");
    let f = d.write("box.reopenscad", SPLIT);
    // each half of the open box lies on its floor, 30 high, with next to nothing unsupported
    let o = run(&["measure", &f, "overhang(\"Box 1\")", "overhang(\"Box 2\")", "overhang(\"Box\")"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let values: Vec<f64> = o.stdout.lines().filter(|l| l.starts_with("overhang(")).map(|l| l.split(" = ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap()).collect();
    assert!(values[0] < 50.0 && values[1] < 50.0, "{}", o.show());
    assert!((values[2] - values[0] - values[1]).abs() < 1e-6, "a split part's overhang is that of its pieces: {}", o.show());
    let o = run(&["export", &f, "-o", &d.path("box.stl")]);
    assert!(o.code == 0 && o.stdout.matches(" × 60.0 × 30.0 mm").count() == 2, "{}", o.show());
    assert!(!run(&["check", &f]).stdout.contains("of overhang"), "nothing worth a note");
    // a written pose is kept, and a bad one is noted in a plain check
    let stood = d.write("stood.reopenscad", &SPLIT.replace("pins=2", "pins=2, print=[[180, 0, 0], [180, 0, 0]]"));
    let o = run(&["check", &stood]);
    assert!(o.code == 0 && o.stdout.contains("  note  \"Box 1\" has ") && o.stdout.contains(" mm² of overhang in print pose"), "{}", o.show());
    // the pins can be sized
    let pins = d.write("pins.reopenscad", &SPLIT.replace("pins=2", "pins=1, pin_d=3, pin_len=7"));
    let o = run(&["measure", &pins, "bounds(\"Box 1\")[1].x"]);
    assert!(o.code == 0 && o.stdout.starts_with("bounds(\"Box 1\")[1].x = 157\n"), "the peg stands 7 out: {}", o.show());
}

#[test]
fn checks_at_the_exact_limit_pass_and_reports_show_the_difference() {
    let d = Dir::new("limits");
    // 0.8 + 18.4 is 19.200000000000003, so the far wall is a hair under 0.8
    let f = d.write(
        "wall.reopenscad",
        "part(\"A\") difference() { cube([20, 20, 5]); translate([0.8, 0.8, 2]) cube([18.4, 18.4, 5]); }\npart(\"B\") translate([30, 0, 0]) cube(10);\ncheck(thickness(\"A\") >= 0.8, \"wall\");\ncheck(volume(\"B\") == 1000 && gap(\"A\", \"B\") == 10, \"equal means equal\");\ncheck(bounds(\"A\")[1].z - 5 < 1e-6, \"small numbers show\");\n",
    );
    let o = run(&["check", &f, "--all"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.contains("  pass  wall: thickness 0.8 >= 0.8") && o.stdout.contains("0 < 1e-6"), "{}", o.show());
    // a real miss shows its digits; a compound condition shows each term that failed
    let o = run(&["check", &f, "--also", "check(thickness(\"A\") >= 0.80004, \"really thin\"); check(volume(\"B\") == 999 && gap(\"A\", \"B\") < 5, \"two misses\"); check(volume(\"B\") != 1000 + 1e-10, \"not different\");"]);
    assert_eq!(o.code, 1, "{}", o.show());
    assert!(o.stdout.contains("  fail  really thin: thickness 0.8 < 0.80004"), "{}", o.show());
    assert!(o.stdout.contains("  fail  two misses: volume 1000 != 999; gap 10 >= 5"), "{}", o.show());
    assert!(o.stdout.contains("  fail  not different: volume 1000 == 1000"), "{}", o.show());
    // thickness samples by the part's size: the same part a hundred times smaller measures alike
    let small = d.write("small.reopenscad", "$fe = 0.0002;\ns = 0.01;\npart(\"A\") scale(s) difference() { cube([20, 20, 5]); translate([0.5, 0.5, 2]) cube([19, 19, 5]); cylinder(h=20, d=3, center=true); }\ncheck(abs(thickness(\"A\") / s - 0.5) < 0.002, \"scaled wall\");\n");
    let o = run(&["check", &small, "--all"]);
    assert_eq!(o.code, 0, "{}", o.show());
}

#[test]
fn a_module_of_a_call_result_builds() {
    let d = Dir::new("method");
    let f = d.write("m.reopenscad", "use <std>\npart(\"P\") difference() { cube(10); translate([5, 5, 10]) screw(\"M3\").insert(); }\n");
    let o = run(&["check", &f]);
    assert_eq!(o.code, 0, "{}", o.show());
    let same = d.write("s.reopenscad", "use <std>\ns = screw(\"M3\");\npart(\"P\") difference() { cube(10); translate([5, 5, 10]) s.insert(); }\n");
    let (a, b) = (run(&["measure", &f, "volume(\"P\")"]), run(&["measure", &same, "volume(\"P\")"]));
    assert!(a.code == 0 && a.stdout == b.stdout && !a.stdout.contains("= 1000"), "{}{}", a.show(), b.show());
}

#[test]
fn a_sweep_does_not_call_full_travel_the_tightest_check() {
    let d = Dir::new("sweep-travel");
    let f = d.write("t.reopenscad", "w = 1;\npart(\"P\") cube(10);\npart(\"Q\", ref=true) translate([20, 0, 0]) cube(10);\ncheck(travel(\"P\", [0, 0, 100]) >= 100, \"free travel\");\ncheck(gap(\"P\", \"Q\") >= w, \"real margin\");\n");
    let o = run(&["check", &f, "-D", "w=8:1:11"]);
    assert_eq!(o.code, 1, "{}", o.show());
    let rows: Vec<&str> = o.stdout.lines().skip(2).take(4).collect();
    assert!(rows.iter().all(|r| r.ends_with("real margin")), "{}", o.show());
    assert!(rows[0].contains("+2") && rows[2].contains("+0") && rows[3].contains("-1") && !o.stdout.contains("-0"), "{}", o.show());
    let j = run(&["check", &f, "--json"]);
    assert!(j.stdout.contains("\"detail\":\"travel 100 >= 100\"") && j.stdout.contains("\"margin\":null"), "{}", j.stdout);
}

#[test]
fn an_agent_can_pin_a_comment() {
    let d = Dir::new("add-comment");
    let f = d.write("c.reopenscad", "part(\"Base\") cube([40, 30, 10]);\npart(\"Lid\") translate([0, 0, 10]) cube([40, 30, 2]);\n");
    let o = run(&["comments", &f, "--add", "Is 2 mm enough here?", "--part", "Lid"]);
    assert_eq!((o.code, o.stdout.as_str()), (0, "OK  added comment #1 at [20.0, 15.0, 11.0] on Lid\n"), "{}", o.show());
    let o = run(&["comments", &f, "--add", "And this corner?", "--at", "40,30,0"]);
    assert_eq!((o.code, o.stdout.as_str()), (0, "OK  added comment #2 at [40.0, 30.0, 0.0]\n"), "{}", o.show());
    let o = run(&["comments", &f, "--add", "The whole thing"]);
    assert!(o.code == 0 && o.stdout.contains("at [20.0, 15.0, 6.0]"), "the middle of the design: {}", o.show());
    let o = run(&["comments", &f]);
    assert!(o.first() == "OPEN  3 open comments, 0 resolved" && o.stdout.contains("  #1  Lid at [20.0, 15.0, 11.0]") && o.stdout.contains("   agent\n      Is 2 mm enough here?\n"), "{}", o.show());
    assert!(run(&["check", &f]).stdout.contains("3 open comments"));
    // mistakes are named, and nothing is added
    let o = run(&["comments", &f, "--add", "x", "--part", "Lip"]);
    assert!(o.code == 3 && o.stderr.contains("the design has no part \"Lip\"; did you mean `Lid`?"), "{}", o.show());
    let o = run(&["comments", &f, "--add", "x", "--at", "1,2"]);
    assert!(o.code == 3 && o.stderr.contains("write a point in mm as x,y,z"), "{}", o.show());
    let o = run(&["comments", &f, "--at", "1,2,3"]);
    assert!(o.code == 3 && o.stderr.contains("give `--add \"text\"` with them"), "{}", o.show());
    assert_eq!(run(&["comments", &f]).first(), "OPEN  3 open comments, 0 resolved");
    assert!(run(&["guide", "comments"]).stdout.contains("--add \"Is 2 mm enough here?\" --at 40,25,30 --part Lid"));
}

#[test]
fn a_3mf_is_laid_out_on_plates_that_fit_the_printer() {
    let d = Dir::new("plates");
    let f = d.write("p.reopenscad", "for (i = [0:2]) part(str(\"Tile \", i)) translate([0, 0, i * 20]) cube([100, 100, 5]);\n");
    // no printer: one plate as large as it takes, and the line says so
    let o = run(&["export", &f, "-o", &d.path("all.3mf")]);
    assert!(o.code == 0 && o.first().contains("one plate that is not fitted to any bed (--printer NAME lays out plates that fit)"), "{}", o.show());
    // 220 x 220: two tiles on a row, the second row holds the third
    let o = run(&["export", &f, "-o", &d.path("one.3mf"), "--printer", "220x220x100"]);
    assert!(o.code == 0 && o.first().contains("Tile 0 + Tile 1 + Tile 2") && o.first().contains("210.0 × 210.0 × 5.0 mm, laid out for the given bed (220.0 × 220.0 × 100.0 mm)"), "{}", o.show());
    // 220 x 100: two plates, each a file that reads back within the bed
    let o = run(&["export", &f, "-o", &d.path("two.3mf"), "--printer", "220x100x100"]);
    assert!(o.code == 0 && o.first().starts_with("WROTE  2 files") && o.stdout.contains("two-plate1.3mf: 3MF, Tile 0 + Tile 1, ") && o.stdout.contains("two-plate2.3mf: 3MF, Tile 2, ") && !d.exists("two.3mf"), "{}", o.show());
    let back = d.write("back.reopenscad", "import(\"two-plate1.3mf\");\n");
    let o = run(&["measure", &back, "bounds(\"back\")"]);
    assert!(o.code == 0 && o.stdout.starts_with("bounds(\"back\") = [[0, 0, 0], [210, 100, 5]]"), "{}", o.show());
    // a part larger than the bed is written, and said not to fit
    let o = run(&["export", &f, "-o", &d.path("big.3mf"), "--printer", "90x90x100", "--part", "Tile 0"]);
    assert!(o.code == 0 && o.first().contains("DOES NOT FIT the given bed (90.0 × 90.0 × 100.0 mm): \"Tile 0\""), "{}", o.show());
    // the plate is a 3MF matter
    let o = run(&["export", &f, "-o", &d.path("x.stl"), "--printer", "220x220x100"]);
    assert!(o.code == 3 && o.stderr.contains("--printer lays out the plates of a .3mf"), "{}", o.show());
}

#[test]
fn separate_bodies_say_how_near_they_come() {
    let d = Dir::new("bodies-near");
    let f = d.write("t.reopenscad", "part(\"T\") { cube(10); translate([10, 10, 0]) cube(5); translate([30, 0, 0]) cube(3); }\n");
    let o = run(&["check", &f]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.contains("part \"T\" is 3 separate bodies (1000, 125, 27 mm³); body 2 is 0 mm from body 1 at [10.0, 10.0, 0.0] (they touch but share no face"), "{}", o.show());
    assert!(o.stdout.contains("body 3 is 16.553 mm from body 2 at [30.0, 3.0, 0.0]"), "{}", o.show());
    let o = run(&["check", &f, "--also", "check(len(bodies(\"T\")) == 1, \"one solid\");"]);
    assert!(o.code == 1 && o.stdout.contains("  fail  one solid: len 3 != 1"), "{}", o.show());
}

#[test]
fn the_guide_explains_split_wrap_and_curve_error() {
    let split = run(&["guide", "split"]).stdout;
    for needle in ["pin_d=", "pin_len=", "per connected area of each cut face", "below the plane", "least unsupported area", "print=[[0, 0, 0], [180, 0, 0]]"] {
        assert!(split.contains(needle), "guide split lacks `{needle}`");
    }
    // what the guide says about wrap holds: x = 0 at the front (-Y), z = 0 on the cylinder
    let wrap = run(&["guide", "wrap"]).stdout;
    assert!(wrap.contains("x = 0 lands at the front") && run(&["guide", "language"]).stdout.contains("A point (x, y, z) goes to ((r + z) sin a, -(r + z) cos a, y)"), "{wrap}");
    let d = Dir::new("guide-facts");
    let f = d.write("w.reopenscad", "part(\"W\") wrap(d=40) translate([-1, 5, 0]) cube([2, 3, 1]);\npart(\"C\") translate([100, 0, 0]) cylinder(h=10, r=5);\n");
    let o = run(&["measure", &f, "bounds(\"W\")[0].y", "bounds(\"W\")[0].z", "bounds(\"W\")[1].z", "volume(\"C\") - 36 / 2 * 25 * sin(360 / 36) * 10"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let v: Vec<f64> = o.stdout.lines().map(|l| l.split(" = ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap()).collect();
    assert!((v[0] + 21.0).abs() < 1e-9 && v[1] == 5.0 && v[2] == 8.0, "{}", o.show());
    // the segment rule of `guide language`: r = 5 at the default $fe is a 36-gon
    assert!(v[3].abs() < 1e-6 && run(&["guide", "language"]).stdout.contains("r = 5 at the default gives 36"), "{}", o.show());
    assert!(run(&["guide", "checks"]).stdout.contains("closer than a billionth"));
    assert!(run(&["guide", "cli"]).stdout.contains("--printer 256x256x256"));
}
