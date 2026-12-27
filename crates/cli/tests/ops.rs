//! The shape operations wired last: one small design each, measured through the command line.

mod common;
use common::*;

fn values(d: &Dir, name: &str, text: &str, exprs: &[&str]) -> Vec<String> {
    let f = d.write(name, text);
    let mut args = vec!["measure", f.as_str()];
    args.extend(exprs);
    let o = run(&args);
    assert_eq!(o.code, 0, "{}", o.show());
    // the value, without the place a measurement adds after it
    o.stdout.lines().map(|l| l.split_once(" = ").unwrap().1.split(" at [").next().unwrap().to_string()).collect()
}

fn volume(d: &Dir, name: &str, body: &str) -> (f64, String) {
    let v = values(d, &format!("{name}.reopenscad"), &format!("part(\"P\") {body}\n"), &["volume(\"P\")", "bounds(\"P\")"]);
    (v[0].parse().unwrap(), v[1].clone())
}

fn error(d: &Dir, name: &str, text: &str) -> String {
    let f = d.write(name, text);
    let o = run(&["check", &f]);
    assert_eq!(o.code, 2, "{}", o.show());
    o.stdout
}

const SQUARE: &str = "[[0,0],[10,0],[10,10],[0,10]]";

#[test]
fn loft_joins_sections() {
    let d = Dir::new("op-loft");
    // a frustum between a 10 mm and a 6 mm square: h/3 * (A1 + A2 + sqrt(A1 A2))
    let (v, b) = volume(&d, "loft", &format!("loft([[0, {SQUARE}], [8, [[2,2],[8,2],[8,8],[2,8]]]]);"));
    assert!((v - 8.0 / 3.0 * (100.0 + 36.0 + 60.0)).abs() < 1e-3, "{v}");
    assert_eq!(b, "[[0, 0, 0], [10, 10, 8]]");
}

#[test]
fn sweep_follows_a_path_and_a_helix() {
    let d = Dir::new("op-sweep");
    let (v, b) = volume(&d, "sweep", "sweep([[0,0,0],[0,0,10]]) square([2,3]);");
    assert!((v - 60.0).abs() < 1e-6, "{v}");
    assert!(b.ends_with(", 10]]"), "{b}");
    // a spring: wire area times the length of the helix
    let (v, _) = volume(&d, "spring", "sweep(helix(d=10, pitch=4, turns=3)) circle(d=1.5);");
    let length = 3.0 * ((std::f64::consts::PI * 10.0).powi(2) + 16.0f64).sqrt();
    let want = std::f64::consts::PI * 0.75 * 0.75 * length;
    assert!((v - want).abs() / want < 0.03, "{v} against {want}");
}

#[test]
fn pipe_is_a_tube_along_points() {
    let d = Dir::new("op-pipe");
    let (v, b) = volume(&d, "pipe", "pipe([[0,0,0],[0,0,20]], d=6, wall=1);");
    let want = std::f64::consts::PI * (9.0 - 4.0) * 20.0;
    assert!((v - want).abs() / want < 0.01, "{v} against {want}");
    assert_eq!(b, "[[-3, -3, 0], [3, 3, 20]]");
    let (bent, b) = volume(&d, "bent", "pipe([[0,0,0],[0,0,20],[20,0,20]], d=6, wall=1, bend=5);");
    assert!(bent > v && b == "[[-3, -3, 0], [20, 3, 23]]", "{bent} {b}");
}

#[test]
fn patch_is_a_sheet_through_a_grid() {
    let d = Dir::new("op-patch");
    let (v, b) = volume(&d, "patch", "patch([[[0,0,0],[10,0,0],[20,0,0]],[[0,10,0],[10,10,0],[20,10,0]],[[0,20,0],[10,20,0],[20,20,0]]], thickness=1);");
    assert!((v - 400.0).abs() < 1e-6, "a flat 20 x 20 sheet, 1 thick: {v} {b}");
    let (v, _) = volume(&d, "dome", "patch([[[0,0,0],[10,0,1],[20,0,0]],[[0,10,1],[10,10,3],[20,10,1]],[[0,20,0],[10,20,1],[20,20,0]]], thickness=1);");
    assert!(v > 400.0 && v < 420.0, "{v}");
}

#[test]
fn wrap_bends_a_solid_around_a_cylinder() {
    let d = Dir::new("op-wrap");
    let (v, _) = volume(&d, "wrap", "wrap(d=20) cube([30, 10, 2]);");
    let (flat, _) = volume(&d, "flat", "cube([30, 10, 2]);");
    assert_eq!(flat, 600.0);
    assert!(v > 600.0 && v < 700.0, "the outside of the bend stretches: {v}");
    assert!(error(&d, "wrap2d.reopenscad", "part(\"P\") wrap(d=20) square(5);\n").contains("wrap"));
}

#[test]
fn shell_hollows_an_extrusion_or_a_loft_and_nothing_else() {
    let d = Dir::new("op-shell");
    let (cup, b) = volume(&d, "cup", "shell(1, open=\"top\") linear_extrude(15) square(20);");
    assert!((cup - (400.0 * 15.0 - 324.0 * 14.0)).abs() < 1e-6, "{cup}");
    assert_eq!(b, "[[0, 0, 0], [20, 20, 15]]");
    let (tube, _) = volume(&d, "tube", "shell(1, open=\"both\") linear_extrude(15) square(20);");
    assert!((tube - (400.0 - 324.0) * 15.0).abs() < 1e-6, "{tube}");
    // the extrusion may sit under transforms
    let (moved, b) = volume(&d, "moved", "shell(1, open=\"top\") translate([5, 0, 0]) linear_extrude(15) square(20);");
    assert!((moved - cup).abs() < 1e-6 && b == "[[5, 0, 0], [25, 20, 15]]", "{moved} {b}");
    let (vase, _) = volume(&d, "vase", &format!("shell(1, open=\"top\") loft([[0, {SQUARE}], [12, [[-2,-2],[12,-2],[12,12],[-2,12]]]]);"));
    let (solid, _) = volume(&d, "solid", &format!("loft([[0, {SQUARE}], [12, [[-2,-2],[12,-2],[12,12],[-2,12]]]]);"));
    assert!(vase > 0.2 * solid && vase < 0.5 * solid, "{vase} of {solid}");
    for body in ["shell(1) cube(5);", "shell(1) rotate_extrude() translate([5,0]) square(3);", "shell(1) difference() { linear_extrude(5) square(9); cube(2); }"] {
        let e = error(&d, "bad.reopenscad", &format!("part(\"P\") {body}\n"));
        assert!(e.contains("hollowing it isn't reliable") && e.contains("bad.reopenscad:1"), "{e}");
    }
}

#[test]
fn a_surface_that_passes_through_itself_fails_the_build() {
    let d = Dir::new("op-selfx");
    let e = error(&d, "twist.reopenscad", "part(\"P\") linear_extrude(20, twist=180, slices=1) translate([2,0]) square([10,4]);\n");
    assert!(e.contains("the twisted solid passes through itself: the faces at [") && e.contains("twist.reopenscad:1"), "{e}");
    // enough slices, and the same twist is a solid
    let (v, _) = volume(&d, "fine", "linear_extrude(20, twist=180) translate([2,0]) square([10,4]);");
    assert!((v - 800.0).abs() < 10.0, "{v}");

    // two closed tetrahedra that pass through each other
    let tet = |o: f64| {
        let v = [[o, o, o], [o + 10.0, o, o], [o, o + 10.0, o], [o, o, o + 10.0]];
        [[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]].iter().map(|t| format!("facet normal 0 0 0\n outer loop\n{} endloop\nendfacet\n", t.iter().map(|i| format!("  vertex {} {} {}\n", v[*i][0], v[*i][1], v[*i][2])).collect::<String>())).collect::<String>()
    };
    d.write("crossed.stl", &format!("solid x\n{}{}endsolid x\n", tet(0.0), tet(1.0)));
    let e = error(&d, "crossed.reopenscad", "part(\"P\") import(\"crossed.stl\");\n");
    assert!(e.contains("the surface of \"crossed.stl\" passes through itself") && e.contains(" at ["), "{e}");
    d.write("apart.stl", &format!("solid x\n{}{}endsolid x\n", tet(0.0), tet(20.0)));
    let (v, _) = volume(&d, "apart", "import(\"apart.stl\");");
    assert!((v - 2.0 * 1000.0 / 6.0).abs() < 1e-3, "{v}");
}

#[test]
fn thread_arguments_reach_the_thread() {
    let d = Dir::new("op-thread");
    let v = values(
        &d,
        "t.reopenscad",
        "part(\"A\") thread(d=6, pitch=1, h=5);\npart(\"B\") translate([10,0,0]) thread(d=6, pitch=1, h=5, fit=0.135);\npart(\"C\") translate([20,0,0]) thread(d=6, pitch=1, h=5, fit=0);\npart(\"D\") translate([30,0,0]) thread(d=6, pitch=1, h=5, lead_in=[1, 1]);\npart(\"E\") translate([40,0,0]) thread(d=6, pitch=1, h=5, left=true, starts=2);\n",
        &["volume(\"A\")", "volume(\"B\")", "volume(\"C\")", "volume(\"D\")", "volume(\"E\")"],
    );
    let v: Vec<f64> = v.iter().map(|x| x.parse().unwrap()).collect();
    assert_eq!(v[0], v[1], "no fit means the thread's own default, 0.135 x pitch");
    assert!(v[2] > v[0] + 5.0, "fit=0 is a fuller thread: {v:?}");
    assert!(v[3] < v[0] - 1.0, "a lead-in takes material away: {v:?}");
    assert!(v[4] > 0.0 && (v[4] - v[0]).abs() < 0.05 * v[0], "{v:?}");
}

#[test]
fn a_thread_without_fit_uses_its_own_default_inside_and_outside() {
    // `fit` left out must reach the thread as left out, for a bolt and for a hole
    let d = Dir::new("op-thread-fit");
    let nut = |fit: &str, x: i32| format!("translate([{x}, 0, 0]) difference() {{ cylinder(d=12, h=5); translate([0, 0, -1]) thread(d=6, pitch=1, h=7, internal=true{fit}); }}");
    let src = format!("part(\"N\") {}\npart(\"N135\") {}\npart(\"N2\") {}\npart(\"B\") translate([60, 0, 0]) thread(d=6, pitch=1, h=5);\npart(\"B135\") translate([80, 0, 0]) thread(d=6, pitch=1, h=5, fit=0.135);\n", nut("", 0), nut(", fit=0.135", 20), nut(", fit=0.2", 40));
    let v = values(&d, "t.reopenscad", &src, &["volume(\"N\")", "volume(\"N135\")", "volume(\"N2\")", "volume(\"B\")", "volume(\"B135\")"]);
    let v: Vec<f64> = v.iter().map(|x| x.parse().unwrap()).collect();
    assert_eq!(v[0], v[1], "{v:?}");
    assert!(v[2] < v[0] - 0.5, "a looser hole is a bigger hole: {v:?}");
    assert_eq!(v[3], v[4], "{v:?}");
}

#[test]
fn about_moves_the_pivot() {
    let d = Dir::new("op-about");
    let v = values(&d, "ab.reopenscad", "part(\"A\") cube([10,2,2]);\npart(\"B\") translate([0,5,0]) cube([10,2,2]);\n", &["gap(\"A\",\"B\")", "gap(\"A\",\"B\",rotate=[0,0,90])", "gap(\"A\",\"B\",rotate=[0,0,90],about=[20,0,0])"]);
    assert_eq!(v, ["3", "0", "17"], "about its own centre the bar swings into B; about [20, 0, 0] it swings away");
    let v = values(
        &d,
        "screw.reopenscad",
        "part(\"Nut\") difference() { cube([20,20,4], center=true); cylinder(d=8, h=10, center=true); }\npart(\"Bolt\") translate([0,0,10]) cylinder(d=6, h=10);\n",
        &["travel(\"Bolt\",[0,0,-30],turn=90)", "travel(\"Bolt\",[0,0,-30],turn=90,about=[0,0,0])", "travel(\"Bolt\",[0,0,-30],turn=90,about=[8,0,0])"],
    );
    assert_eq!((v[0].as_str(), v[1].as_str()), ("30", "30"));
    assert!(v[2].parse::<f64>().unwrap() < 10.0, "turning about an axis off the hole, the bolt hits the nut: {v:?}");
    let f = d.write("bad.reopenscad", "part(\"A\") cube(1);\npart(\"B\") translate([5,0,0]) cube(1);\n");
    let o = run(&["measure", &f, "gap(\"A\",\"B\",rotate=[0,0,9],about=7)"]);
    assert_eq!(o.code, 2);
    assert!(o.stdout.contains("`about` must be a point [x, y, z] or a frame"), "{}", o.show());
}

#[test]
fn echoes_print_once_and_the_guide_follows_the_implementation() {
    let d = Dir::new("op-echo");
    let f = d.write("e.reopenscad", "w = 4;\necho(width = w);\npart(\"A\") cube(w);\n");
    d.write("e.measure.reopenscad", "row(\"w\", model=w);\n");
    for args in [vec!["measure", f.as_str(), "w"], vec!["measure", f.as_str()], vec!["check", f.as_str()]] {
        let o = run(&args);
        assert_eq!(o.stderr.matches("width = 4").count(), 1, "{args:?}: {}", o.show());
    }
    let o = run(&["guide", "reference"]);
    assert_eq!(o.code, 0);
    for name in ["thread(d, pitch, h, fit=", "loft(", "shell(", "gap(", "travel("] {
        assert!(o.stdout.contains(name), "{name}");
    }
    let o = run(&["guide", "thread"]);
    assert!(o.stdout.starts_with("thread(d, pitch, h, fit=") && o.stdout.lines().count() >= 2, "{}", o.show());
    assert!(run(&["guide", "topics"]).stdout.contains("reference"));
    assert_eq!(run(&["guide", "no-such-thing"]).code, 3);
}

#[test]
fn a_spring_keeps_its_profile_pointing_away_from_the_axis() {
    let d = Dir::new("op-spring");
    // a 4 x 1 wire: 4 across the radius, 1 along the axis
    let v = values(&d, "s.reopenscad", "part(\"S\") sweep(helix(d=20, pitch=6, turns=2)) square([4, 1], center=true);\n", &["bounds(\"S\")", "volume(\"S\")"]);
    let b: Vec<f64> = v[0].replace(['[', ']'], "").split(',').map(|x| x.trim().parse().unwrap()).collect();
    assert!((b[0] + 12.0).abs() < 0.01 && (b[3] - 12.0).abs() < 0.01, "the wire reaches from radius 8 to 12: {v:?}");
    assert!(b[2] > -0.6 && b[2] < -0.4 && (b[5] - 12.5).abs() < 0.1, "and is 1 thick along the axis: {v:?}");
    let length = 2.0 * ((std::f64::consts::PI * 20.0).powi(2) + 36.0f64).sqrt();
    assert!((v[1].parse::<f64>().unwrap() - 4.0 * length).abs() < 0.02 * 4.0 * length, "{v:?}");
}

const MARKED: &str = r#"// Requirements: a case for the board
// Decisions: the lid lifts off
wall = 2; // wall thickness, mm
gapz = 1;
part("Case") difference() { cube([40, 30, 20]); translate([wall, wall, wall]) cube([40 - 2*wall, 30 - 2*wall, 20]); }
part("Lid") translate([0, 0, 20 + gapz]) cube([40, 30, 2]);
part("Pin") translate([20, 15, 1]) cylinder(d=4, h=6);
check(gap("Lid", "Case") >= 2, "lid clears the case");
check(thickness("Case") >= 2.5, "walls are stiff");
check(travel("Lid", [0, 0, -10]) >= 5, "lid pushes down");
check(overlap("Case", "Pin") == 0, "pin is clear");
check(gap("Lid", "Pin") >= 1, "lid clears the pin");
"#;

#[test]
fn checks_name_both_sides() {
    let d = Dir::new("op-marks");
    let f = d.write("c.reopenscad", MARKED);
    let o = run(&["check", &f]);
    assert_eq!(o.code, 1, "{}", o.show());
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert_eq!(lines[1], "  fail  lid clears the case: gap 1 < 2 at [0.0, 0.0, 21.0] (Lid) / [0.0, 0.0, 20.0] (Case)   c.reopenscad:8");
    assert!(lines[2].starts_with("  fail  walls are stiff: thickness 2 < 2.5 at [") && !lines[2].contains("(Case)"), "{}", o.show());
    assert!(lines[3].starts_with("  fail  lid pushes down: travel 1 < 5 at [") && lines[3].contains("(Lid against Case)"), "{}", o.show());
    assert!(lines[4].contains("overlap 12.4233 != 0 at [20.0, 15.0, 1.5] (Case against Pin)"), "{}", o.show());
    assert_eq!(lines.len(), 5, "a passing check says nothing: {}", o.show());
    let j = reopenscad::json::Json::parse(run(&["check", &f, "--json"]).stdout.trim()).unwrap();
    let checks = j.get("checks").unwrap().as_arr().unwrap();
    let marks = |i: usize| checks[i].get("marks").unwrap().as_arr().unwrap().iter().map(|m| (m.get("part").unwrap().as_str().unwrap_or("").to_string(), m.get("label").unwrap().as_str().unwrap().to_string(), m.get("at").unwrap().as_vec3().unwrap())).collect::<Vec<_>>();
    assert_eq!(marks(0), vec![("Lid".into(), "closest point".into(), [0.0, 0.0, 21.0]), ("Case".into(), "closest point".into(), [0.0, 0.0, 20.0])]);
    assert_eq!(marks(1).iter().map(|m| m.1.as_str()).collect::<Vec<_>>(), ["thinnest wall", "wall face", "opposite wall face"]);
    assert_eq!(marks(2).iter().map(|m| (m.0.as_str(), m.1.as_str())).collect::<Vec<_>>(), [("Lid", "contact"), ("Case", "blocks"), ("", "where that point set off")]);
    assert_eq!(marks(3).iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["Case", "Pin"]);
    // a measured distance has both ends: the mark with a `to`
    let stick = |i: usize| checks[i].get("marks").unwrap().as_arr().unwrap().iter().find_map(|m| Some((m.get("at")?.as_vec3()?, m.get("to")?.as_vec3()?)));
    let long = |i: usize| stick(i).map(|(a, b)| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt());
    assert_eq!(stick(0), Some(([0.0, 0.0, 21.0], [0.0, 0.0, 20.0])));
    assert!((long(1).unwrap() - 2.0).abs() < 1e-9, "both faces of the wall");
    let (hit, from) = stick(2).unwrap();
    // and the last two marks are always its ends
    for i in [0, 1, 2, 4] {
        let (m, (a, b)) = (marks(i), stick(i).unwrap());
        let ends = [m[m.len() - 2].2, m[m.len() - 1].2];
        assert!(ends == [a, b] || ends == [b, a], "{i}: {ends:?} {a:?} {b:?}");
    }
    assert!((hit[2] - 20.0).abs() < 1e-6 && (from[2] - 21.0).abs() < 1e-6 && (hit[0] - from[0]).abs() < 1e-9, "where it hits, and where that point set off: {hit:?} {from:?}");
    assert_eq!(stick(3), None, "a shared volume is no distance");
    // what a failed check asks for, not the opposite that was found
    let need = &checks[0].get("needs").unwrap().as_arr().unwrap()[0];
    assert_eq!((need.get("op").unwrap().as_str(), need.get("words").unwrap().as_str(), need.get("met").unwrap().as_bool()), (Some(">="), Some("at least 2"), Some(false)));
    assert_eq!(marks(4).len(), 2, "passing checks carry their marks too");
    assert_eq!(checks[0].get("at").unwrap().as_vec3(), Some([0.0, 0.0, 21.0]), "the first mark is `at`");
}

#[test]
fn info_shows_the_header_and_what_parameters_mean() {
    let d = Dir::new("op-info");
    let f = d.write("c.reopenscad", MARKED);
    let o = run(&["info", &f]);
    assert_eq!(o.code, 0, "{}", o.show());
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert_eq!((lines[1], lines[2], lines[3]), ("header", "  Requirements: a case for the board", "  Decisions: the lid lifts off"), "{}", o.show());
    assert!(o.stdout.contains("  wall  = 2  wall thickness, mm   c.reopenscad:3") && o.stdout.contains("  gapz  = 1   c.reopenscad:4"), "{}", o.show());
    let j = run(&["info", &f, "--json"]).stdout;
    assert!(j.contains("\"header\":[\"Requirements: a case for the board\",\"Decisions: the lid lifts off\"]") && j.contains("\"name\":\"wall\",\"value\":2,\"description\":\"wall thickness, mm\"") && j.contains("\"name\":\"gapz\",\"value\":1,\"description\":null"), "{j}");
    // a long header is cut, and says by how much
    let long: String = (0..20).map(|i| format!("// line {i}\n")).collect();
    let f = d.write("long.reopenscad", &format!("{long}cube(1);\n"));
    let o = run(&["info", &f]);
    assert!(o.stdout.contains("  line 11\n  … 8 more lines\n") && !o.stdout.contains("line 12"), "{}", o.show());
}

#[test]
fn measure_with_another_revision() {
    let d = Dir::new("op-with");
    let f = d.write("c.reopenscad", MARKED);
    d.write("c.measure.reopenscad", "row(\"case height\", nominal=20, model=bounds(\"Case\")[1].z);\nrow(\"lid top\", model=bounds(\"Lid\")[1].z);\n");
    // a repository of its own, inside the test's folder only
    let git = |args: &[&str]| {
        let o = std::process::Command::new("git").current_dir(&d.0).args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"]).args(args).env("GIT_CEILING_DIRECTORIES", d.0.parent().unwrap()).output().expect("git runs");
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    };
    git(&["init", "-q", "."]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "one"]);
    let o = run(&["measure", &f, "--with", "@HEAD"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.contains("  same  every value equals @HEAD") && !o.stdout.contains("change"), "{}", o.show());

    d.write("c.reopenscad", &MARKED.replace("gapz = 1;", "gapz = 2.5;"));
    let o = run(&["measure", &f, "--with", "@HEAD"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let rows: Vec<Vec<&str>> = o.stdout.lines().map(|l| l.split_whitespace().collect()).collect();
    assert_eq!(rows[0], ["nominal", "model", "difference", "model", "@HEAD", "change"], "{}", o.show());
    assert_eq!(rows[1], ["case", "height", "20", "20", "+0", "20", "+0"]);
    assert_eq!(rows[2], ["lid", "top", "-", "24.5", "-", "23", "+1.5"]);
    let j = run(&["measure", &f, "--with", "HEAD", "--json"]).stdout;
    assert!(j.contains("\"with\":\"@HEAD\"") && j.contains("\"before\":{\"model\":23},\"change\":{\"nominal\":null,\"model\":1.5}"), "{j}");
    // expressions, the same way
    let o = run(&["measure", &f, "gap(\"Lid\",\"Case\")", "volume(\"Case\")", "--with", "@HEAD"]);
    assert_eq!(o.stdout, "gap(\"Lid\",\"Case\") = 2.5 at [0.0, 0.0, 22.5] (Lid) / [0.0, 0.0, 20.0] (Case)   @HEAD: 1, change +1.5\nvolume(\"Case\") = 7152   @HEAD: the same\n", "{}", o.show());
    let o = run(&["measure", &f, "--with", "@no-such-revision"]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("at revision no-such-revision"), "{}", o.show());
    assert_eq!(run(&["measure", &f, "--with", "@"]).code, 3);
}
