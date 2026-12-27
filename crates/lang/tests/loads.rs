//! Materials, setups and the solver's settings: syntax, validation, what lands in the scene.
mod common;
use common::*;
use reopenscad_lang::*;

const PARTS: &str = "part(\"Wall\", ref=true) translate([-10, -40, -40]) cube([10, 80, 80]);\npart(\"Arm\") cube([100, 16, 6]);\n";

fn design(rest: &str) -> String {
    format!("{PARTS}{rest}")
}

/// An error in the text after the two parts; `line` counts from there.
fn bad(rest: &str, kind: ErrorKind, line: u32, needles: &[&str]) {
    expect_err(&design(rest), kind, line + 2, needles);
}

fn setup(body: &str) -> String {
    format!("loads(\"shelf\", lasting=\"short\") {{\n{body}\n}}")
}

const HOLD: &str = "fix(\"Arm\", on=\"Wall\");";
const PUSH: &str = "force(\"Arm\", [0, 0, -10], in=[[90, 0, 5], [100, 16, 6]]);";

#[test]
fn a_full_setup_lands_in_the_scene() {
    let s = ev(&design(
        "state(\"open\") move(\"Arm\", [0, 0, 5]);\nseats = [frame([6, 8, 3], [0, 90, 0]), frame([6, 8, 5], [0, 90, 0])];\nloads(\"shelf\", lasting=\"sustained\", state=\"open\") {\n  fix(\"Arm\", in=[[1, 0, 0], [0, 16, 6]]);\n  rest(\"Arm\", on=\"Wall\");\n  screw(\"Arm\", at=seats, head=8, d=4.5, into=\"Wall\");\n  for (x = [40, 60]) force(\"Arm\", [0, 0, -weight_of(kg=2)], at=[x, 8, 6], d=10);\n  gravity();\n}",
    ));
    let l = s.setup("shelf").unwrap();
    assert_eq!((l.lasting, l.state.as_str(), l.part.as_str()), (Lasting::Sustained, "open", "Arm"));
    assert_eq!(l.supports.len(), 3);
    assert_eq!(l.supports[0].kind, SupportKind::Fix(Where::Box { lo: [0.0; 3], hi: [1.0, 16.0, 6.0] }), "corners in any order");
    assert_eq!(l.supports[1].kind, SupportKind::Rest(Where::On("Wall".into())));
    match &l.supports[2].kind {
        SupportKind::Screw { at, head, d, into } => assert_eq!((at.len(), *head, *d, into.as_deref()), (2, 8.0, 4.5, Some("Wall"))),
        k => panic!("{k:?}"),
    }
    assert_eq!(l.loads.len(), 3);
    match &l.loads[1].kind {
        LoadKind::Force { force, at } => {
            assert!((force[2] + 19.6133).abs() < 1e-9);
            assert_eq!(*at, Where::Near { points: vec![[60.0, 8.0, 6.0]], d: 10.0 });
        }
        k => panic!("{k:?}"),
    }
    assert_eq!(l.loads[2].kind, LoadKind::Gravity);
    assert_eq!(l.others(), ["Wall"]);
    assert_eq!((s.grid, s.safety), (None, 2.0));
}

#[test]
fn pressure_and_torque_land_in_the_scene() {
    let s = ev(&design(&setup(&format!("{HOLD} pressure(\"Arm\", 0.2, in=[[0, 0, 6], [100, 16, 6]]); torque(\"Arm\", [500, 0, 0], on=\"Wall\");"))));
    let l = &s.loads[0].loads;
    assert_eq!(l[0].kind, LoadKind::Pressure { mpa: 0.2, at: Where::Box { lo: [0.0, 0.0, 6.0], hi: [100.0, 16.0, 6.0] } });
    assert_eq!(l[1].kind, LoadKind::Torque { moment: [500.0, 0.0, 0.0], at: Where::On("Wall".into()) });
    assert_eq!((l[0].kind.verb(), l[1].kind.verb()), ("pressure", "torque"));
    // the names stay free outside a setup
    assert_eq!(ev("module pressure() cube(3);\npressure();").parts[0].node.op, "cube");
}

#[test]
fn surfaces_take_a_box_a_part_or_points() {
    let s = ev(&design(&setup(&format!("fix(\"Arm\", [[0, 0, 0], [0, 16, 6]]); force(\"Arm\", [0, 0, -1], at=frame([50, 8, 6], [0, 0, 0]), d=5); force(\"Arm\", [0, 0, -1], at=[frame([1, 2, 3]), frame([4, 5, 6])], d=5); force(\"Arm\", [0, 0, -1], at=[[1, 2, 3], [4, 5, 6]], d=5); force(\"Arm\", [1, 0, 0], on=\"Wall\");"))));
    let l = &s.loads[0];
    let near = |i: usize| match &l.loads[i].kind {
        LoadKind::Force { at: Where::Near { points, .. }, .. } => points.clone(),
        k => panic!("{k:?}"),
    };
    assert_eq!(near(0), [[50.0, 8.0, 6.0]]);
    assert_eq!(near(1), [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]);
    assert_eq!(near(1), near(2));
}

#[test]
fn setup_errors() {
    use ErrorKind::*;
    bad(&format!("loads(\"shelf\") {{ {HOLD} {PUSH} }}"), Arguments, 1, &["loads \"shelf\" has no lasting=", "\"short\"", "\"sustained\" (hours or more", "\"cyclic\""]);
    bad(&format!("loads(\"shelf\", lasting=\"sustaned\") {{ {HOLD} {PUSH} }}"), Arguments, 1, &["got \"sustaned\"", "did you mean `sustained`?"]);
    bad("loads(\"shelf\", lasting=\"short\");", Arguments, 1, &["loads() is empty", "fix(\"Arm\""]);
    bad(&setup(PUSH), Scene, 1, &["loads \"shelf\" holds nothing in place"]);
    bad(&setup(HOLD), Scene, 1, &["has supports but no load", "gravity()"]);
    bad(&setup(&format!("{HOLD} {PUSH} cube(1);")), Scene, 2, &["contains a `cube`", "builds nothing"]);
    bad(&format!("{}\n{}", setup(&format!("{HOLD} {PUSH}")), setup(&format!("{HOLD} {PUSH}"))), Scene, 4, &["loads \"shelf\" already exists"]);
    bad(&format!("loads(\"shelf\", lasting=\"short\", state=\"opened\") {{ {HOLD} {PUSH} }}\nstate(\"open\") {{}}"), Scene, 1, &["names state \"opened\"", "did you mean `open`?"]);
    bad(HOLD, Scene, 1, &["fix() belongs inside a loads() block"]);
    bad("gravity();", Scene, 1, &["gravity() belongs inside a loads() block"]);
    bad(&format!("translate([0, 0, 5]) {}", setup(&format!("{HOLD} {PUSH}"))), Scene, 1, &["translate() around a loads() setup has no effect"]);
    bad(&setup(&format!("{HOLD} translate([0, 0, 5]) {PUSH}")), Scene, 2, &["assembly coordinates"]);
    bad(&format!("part(\"P\") {{ cube(1); {} }}", setup(HOLD)), Scene, 1, &["loads(\"shelf\") is inside part(\"P\")"]);
    bad(&setup(&format!("{HOLD} state(\"x\") {{}}")), Scene, 2, &["state(\"x\") is inside loads()"]);
}

#[test]
fn support_and_force_errors() {
    use ErrorKind::*;
    let with = |hold: &str, push: &str| setup(&format!("{hold}\n{push}"));
    bad(&with("fix(\"Arn\", on=\"Wall\");", PUSH), Scene, 3, &["this force() names \"Arm\"", "one setup loads one part"]);
    bad(&with("fix(\"Arn\", on=\"Wall\");", "gravity();"), Scene, 2, &["fix() in loads \"shelf\" names part \"Arn\"", "did you mean `Arm`?"]);
    bad(&with("fix(\"Arm\", on=\"Wal\");", PUSH), Scene, 2, &["names part \"Wal\"", "did you mean `Wall`?"]);
    bad(&with("fix(\"Arm\", on=\"Arm\");", PUSH), Scene, 2, &["`on` must name another part"]);
    bad(&with("fix(\"Arm\");", PUSH), Arguments, 2, &["say which surface", "on=\"Other part\""]);
    bad(&with("fix(\"Arm\", on=\"Wall\", in=[[0, 0, 0], [1, 1, 1]]);", PUSH), Arguments, 2, &["`in` and `on` are given together"]);
    bad(&with("fix(\"Arm\", at=[0, 0, 0]);", PUSH), Arguments, 2, &["`at=` also needs `d=`"]);
    bad(&with("fix(\"Arm\", on=\"Wall\", d=4);", PUSH), Arguments, 2, &["`d=` goes with `at=`"]);
    bad(&with("fix(\"Arm\", at=\"here\", d=4);", PUSH), Type, 2, &["`at` must be a point [x, y, z], a frame"]);
    bad(&with("fix(\"Arm\", in=[[0, 0], [1, 1]]);", PUSH), Type, 2, &["`in` must be a box [[x0, y0, z0]"]);
    bad(&with(HOLD, "force(\"Arm\", in=[[0, 0, 0], [1, 1, 1]]);"), Arguments, 3, &["force() needs `force`"]);
    bad(&with(HOLD, "force(\"Arm\", [0, 0, 0], on=\"Wall\");"), Arguments, 3, &["pushes on nothing"]);
    bad(&with(HOLD, "gravity(); gravity();"), Scene, 3, &["gravity() twice"]);
    bad(&with("screw(\"Arm\", at=frame([6, 0, 0]), head=4, d=4.5);", PUSH), Arguments, 2, &["the head (4 mm) must be wider than its hole (4.5 mm)"]);
    bad(&with("screw(\"Arm\", at=[6, 0, 0], head=8, d=4.5);", PUSH), Type, 2, &["`at` must be a frame or a list of frames"]);
    bad(&with("screw(\"Arm\", at=frame([6, 0, 0]), head=8, d=4.5, onto=\"Wall\");", PUSH), UnknownName, 2, &["screw() has no parameter `onto`", "did you mean `into`?"]);
    bad(&with(HOLD, "torque(\"Arm\", 5, on=\"Wall\");"), Type, 3, &["`torque` must be"]);
    bad(&with(HOLD, "torque(\"Arm\", [0, 0, 0], on=\"Wall\");"), Arguments, 3, &["turns nothing", "N mm"]);
    bad(&with(HOLD, "pressure(\"Arm\", 0, on=\"Wall\");"), Arguments, 3, &["1 bar is 0.1"]);
    bad(&with(HOLD, "pressure(\"Arm\", 0.1);"), Arguments, 3, &["pressure(): say which surface"]);
    bad(&with(HOLD, "pressure(\"Arm\", 0.1, on=\"Wal\");"), Scene, 3, &["names part \"Wal\""]);
    bad(&with(HOLD, "slide(\"Arm\");"), UnknownName, 3, &["unknown module `slide`", "comes in a later version"]);
    bad(&with(HOLD, "forse(\"Arm\", [0, 0, -1], on=\"Wall\");"), UnknownName, 3, &["did you mean `force`?"]);
    expect_err("part(\"Flat\") square(5);\nloads(\"a\", lasting=\"short\") { fix(\"Flat\", in=[[0, 0, 0], [1, 1, 1]]); gravity(); }", Geometry, 2, &["\"Flat\", which is 2D"]);
}

#[test]
fn built_in_statements_win_inside_loads_and_the_design_wins_outside() {
    // the design's own module is fine as long as no setup uses the name
    let s = ev("module rest() cube(3);\nrest();");
    assert_eq!(s.parts[0].node.op, "cube");
    let f = expect_err(&design(&format!("module fix(p) cube(3);\n{}", setup(&format!("{HOLD} {PUSH}")))), ErrorKind::Scene, 5, &["inside loads(), `fix` is the built-in statement", "own module `fix`"]);
    assert_eq!(f.diagnostic.notes[0].span.line, 3, "the other one is named too");
    // the library's screw() component and the statement live side by side
    let s = ev(&format!("use <std>\nb = screw(\"M4\");\n{}{}", PARTS, setup(&format!("screw(\"Arm\", at=frame([6, 8, 6]), head=b.d * 2, d=4.5); {PUSH}"))));
    assert_eq!(s.loads[0].supports[0].verb(), "screw");
    expect_err("use <std>\nscrew(\"M4\");", ErrorKind::Type, 2, &["`screw` is a component"]);
    // modules may hold setup statements
    let s = ev(&design(&format!("module mounts() {HOLD}\n{}", setup(&format!("mounts(); {PUSH}")))));
    assert_eq!(s.loads[0].supports.len(), 1);
}

#[test]
fn settings_are_top_level_only() {
    use ErrorKind::*;
    let s = ev("$grid = 0.5; $safety = 3; $material = material(\"PETG\", infill=40, walls=3);\npart(\"A\") cube(1); part(\"B\", material=material(\"AL6061-T6\")) cube(2); part(\"R\", ref=true) cube(3);");
    assert_eq!((s.grid, s.safety), (Some(0.5), 3.0));
    let of = |n: &str| s.part(n).unwrap().material.as_ref().map(|m| m.name.clone());
    assert_eq!((of("A"), of("B"), of("R")), (Some("PETG".into()), Some("AL6061-T6".into()), None));
    assert!(s.part("A").unwrap().default_material && !s.part("B").unwrap().default_material);
    for (src, line) in [
        ("module m() { $grid = 1; cube(1); }\nm();", 1),
        ("translate([0, 0, 1], $grid=1) cube(1);", 1),
        ("module m() cube(1);\nm($safety=3);", 2),
        ("let ($grid = 1) cube(1);", 1),
        ("cube(1);\ncheck(true, \"x\", $grid=1);", 2),
    ] {
        expect_err(src, Scene, line, &["holds for the whole design", "top level", "-D"]);
    }
    expect_err("$grid = 0;\ncube(1);", Type, 1, &["`$grid` is the edge of one solver cube in mm"]);
    expect_err("$safety = \"high\";\ncube(1);", Type, 1, &["`$safety` is how many times stronger"]);
    expect_err("$material = \"PETG\";\ncube(1);", Type, 1, &["write material(\"PETG\", infill=40, walls=3)"]);
    expect_err("part(\"A\", material=\"PETG\") cube(1);", Type, 1, &["`material` must be a material", "write material(\"PETG\""]);
    // -D wins over the file, and works without one
    let d = |src: &str, v: &str| evaluate_source("t", src, &NoHost, &EvalOptions { overrides: vec![("$grid".into(), v.into())], ..Default::default() }).unwrap().grid;
    assert_eq!(d("$grid = 2;\ncube(1);", "0.5"), Some(0.5));
    assert_eq!(d("cube(1);", "0.5"), Some(0.5));
    // reading them
    assert_eq!(ev("cube(1); echo($safety, $grid);").echoes[0].text, "2, undef");
}

fn mat(src: &str) -> materials::Material {
    materials::Material::from_value(&val(src)).unwrap_or_else(|| panic!("{src} is no material"))
}

#[test]
fn table_materials_and_overrides() {
    let m = mat("material(\"PETG\", infill=40, walls=3)");
    assert_eq!((m.e, m.e_z, m.s, m.s_z, m.nu, m.density), (1500.0, 1100.0, 34.0, 23.0, 0.38, 1.27));
    assert!(approx(m.g_z, 0.85 * 1500.0 / 2.76) && approx(m.s_sz, 13.8));
    let p = m.print.clone().unwrap();
    assert_eq!((p.infill, p.walls, p.layer, p.line, p.top, p.pattern.as_str()), (40.0, 3, 0.2, 0.42, None, "gyroid"));
    assert!(m.builtin && !m.metal && m.overridden.is_empty() && m.missing.is_empty());

    let m = mat("material(\"PETG\", infill=25, walls=4, E_z=900, S_z=18)");
    assert_eq!((m.e, m.e_z, m.s_z), (1500.0, 900.0, 18.0));
    assert!(approx(m.s_sz, 0.6 * 18.0), "follows S_z");
    assert_eq!(m.overridden, ["E_z", "S_z"]);

    // a weaker filament is not better across its layers than along them
    let m = mat("material(\"PETG\", infill=25, walls=4, S=20)");
    assert_eq!((m.s, m.s_z), (20.0, 20.0));

    assert_eq!(mat("material(\"PA6-CF\", infill=100, walls=4)").e, 2500.0, "nylon is wet unless told");
    let dry = mat("material(\"PA6-CF\", infill=100, walls=4, dry=true)");
    assert_eq!((dry.e, dry.g_z), (7400.0, 1300.0));
    let alu = mat("material(\"AL6061-T6\")");
    assert!(alu.metal && alu.print.is_none() && approx(alu.fatigue.unwrap(), 96.5 / 276.0));
    assert_eq!(mat("material(\"petg\", infill=40, walls=3)").name, "PETG");

    assert_eq!(mat("material(\"PETG\")").missing, ["infill", "walls"]);
    assert_eq!(mat("material(\"PETG\", infill=40)").missing, ["walls"]);
    assert!(text("material(\"PETG\", infill=40, walls=3)").starts_with("material(PETG, 40 % infill, 3 walls, 0.2 mm layers) {"));
    assert_eq!(num("material(\"PETG\", infill=40, walls=3).S_z"), 23.0);
}

#[test]
fn new_materials() {
    let m = mat("material(\"Tough resin\", E=2200, nu=0.38, S=45, density=1.15)");
    assert!(m.print.is_none() && !m.metal && !m.builtin);
    assert_eq!((m.e_z, m.s_z), (2200.0, 45.0), "solid: the same in every direction");
    let m = mat("material(\"My PETG\", E=1000, nu=0.38, S=40, density=1.27, infill=40, walls=3)");
    assert_eq!((m.e_z, m.s_z, m.s_sz), (800.0, 20.0, 12.0));
    let m = mat("material(\"My CF\", E=1000, nu=0.38, S=40, density=1.27, infill=40, walls=3, fibre=true)");
    assert_eq!((m.e_z, m.s_z), (400.0, 12.0));
    // numbers across the layers say that there are layers: then infill and walls are needed
    assert_eq!(mat("material(\"My PETG\", E=1000, E_z=700, nu=0.38, S=40, density=1.27)").missing, ["infill", "walls"]);
    assert!(mat("material(\"Steel\", E=200000, nu=0.3, S=250, density=7.85, fatigue=0.5)").metal);
}

#[test]
fn material_errors() {
    use ErrorKind::*;
    let e = |call: &str, kind, needles: &[&str]| {
        expect_err(&format!("m = {call};\ncube(1);"), kind, 1, needles);
    };
    e("material(\"PETGG\", infill=40, walls=3)", Arguments, &["unknown material \"PETGG\"", "did you mean `PETG`?", "PLA, PETG, ABS, ASA, TPU95A", "ALSI10MG", "E=2200"]);
    e("material(\"Mine\", E=1000, S=40)", Arguments, &["not in the table", "missing: nu, density"]);
    e("material(\"PLA\", infill=0.4, walls=3)", Type, &["percentage", "write infill=40 for 40 %"]);
    e("material(\"PLA\", infill=140, walls=3)", Type, &["percentage from 0 to 100"]);
    e("material(\"PLA\", infill=0, walls=0)", Arguments, &["leave nothing to carry a load"]);
    e("material(\"PLA\", infill=40, walls=2.5)", Type, &["whole number of perimeter lines"]);
    e("material(\"PLA\", infill=40, walls=3, pattern=\"gyriod\")", Arguments, &["did you mean `gyroid`?"]);
    e("material(\"PLA\", infill=40, walls=3, layer=0.6)", Type, &["layer height"]);
    e("material(\"PLA\", infil=40, walls=3)", UnknownName, &["no parameter `infil`", "did you mean `infill`?"]);
    e("material(\"PLA\", infill=40, walls=3, dry=true)", Arguments, &["no dry numbers for \"PLA\"", "PA6, PA6-CF, PA12-CF"]);
    e("material(\"AL6061-T6\", infill=40)", Arguments, &["not printed in layers", "infill="]);
    e("material(\"AL6061-T6\", S_z=40)", Arguments, &["same in every direction"]);
    e("material(\"PLA\", infill=40, walls=3, S=-3)", Type, &["`S` must be a number above 0"]);
    e("material(\"PLA\", infill=40, walls=3, nu=0.5)", Type, &["`nu` must be below 0.5"]);
    e("material(\"PLA\", infill=40, walls=3, fatigue=0.3)", Arguments, &["`fatigue=` is for metals"]);
    e("material(\"AL6061-T6\", fatigue=96)", Type, &["share of the yield strength"]);
    e("material(\"PLA\", infill=40, walls=3, nu=0.45, E_z=9000)", Type, &["do not describe a solid"]);
    e("weight_of(kg=-1)", Type, &["`kg` must be a mass"]);
}

#[test]
fn result_functions_are_declared_and_later_ones_say_so() {
    use ErrorKind::*;
    expect_err("cube(1);\nx = safety(\"A\", setup=\"s\");", Scene, 2, &["`safety` measures finished parts"]);
    let s = ev("cube(1);\ncheck(strain(\"t\", setup=\"s\") < 5, \"x\");\ncheck(safety(\"t\") > 2, \"y\");");
    let o = s.eval_check(&s.checks[0], &NoHost);
    assert!(o.error.unwrap().message.contains("unknown function `strain`; strain() comes in a later version"));
    let o = s.eval_check(&s.checks[1], &NoHost);
    assert!(o.error.unwrap().message.contains("safety() needs `setup`"));
}

struct Estimates;
impl Host for Estimates {
    fn call(&self, c: &HostCall<'_>) -> HostReply {
        match c.name {
            "deflection" => HostReply::Estimate { value: Value::Num(1.5837), band: vec![[0.112; 2]], marks: vec![Mark::on([1.0, 2.0, 3.0], "t")] },
            "reaction" => HostReply::Estimate { value: Value::vec3([0.0, 1.0, 19.613]), band: vec![[0.1; 2], [0.1; 2], [0.4; 2]], marks: Vec::new() },
            _ => HostReply::Value(Value::Num(3.0)),
        }
    }
}

#[test]
fn estimates_print_their_band() {
    let s = ev("cube(1);\ncheck(deflection(\"t\", setup=\"s\") <= 2.5);\ncheck(2 > reaction(\"t\", setup=\"s\")[2]);\ncheck(max(deflection(\"t\", setup=\"s\"), 1) <= 1.5);\ncheck(thickness(\"t\") > 2);");
    let detail = |i: usize| s.eval_check(&s.checks[i], &Estimates).detail;
    assert_eq!(detail(0), "deflection 1.58 ± 0.11 <= 2.5");
    assert_eq!(detail(1), "2 <= 19.6 ± 0.4");
    assert_eq!(detail(2), "max 1.58 ± 0.11 > 1.5");
    assert_eq!(detail(3), "thickness 3 > 2");
    assert_eq!(s.eval_check(&s.checks[0], &Estimates).at, Some([1.0, 2.0, 3.0]));
    assert_eq!(fmt_banded(2.813, 0.34), "2.8 ± 0.3");
    assert_eq!(fmt_banded(-0.001, 0.2), "0.0 ± 0.2");
}

#[test]
fn the_table_prints() {
    let t = material_table();
    for n in ["PETG ", "PA6-CF dry", "ALSI10MG"] {
        assert!(t.contains(n), "{t}");
    }
}

// ---------- conditions proved over whole bands ----------

/// d is somewhere in 1.8 to 2.2, r in [-1 to 1, 4 to 5, 0]; other functions give 3.
struct Bands;
impl Host for Bands {
    fn call(&self, c: &HostCall<'_>) -> HostReply {
        match c.name {
            "deflection" => HostReply::Within { low: vec![1.8], high: vec![2.2] },
            "reaction" => HostReply::Within { low: vec![-1.0, 4.0, 0.0], high: vec![1.0, 5.0, 0.0] },
            "safety" => HostReply::Within { low: vec![3.0], high: vec![f64::INFINITY] },
            "gap" => HostReply::Unknown("no such measurement".into()),
            _ => HostReply::Value(Value::Num(3.0)),
        }
    }
}

#[test]
fn a_condition_is_proved_only_when_no_number_in_the_band_breaks_it() {
    let words = |c: &str| c.replace("#d", "deflection(\"t\", setup=\"s\")").replace("#r", "reaction(\"t\", setup=\"s\")").replace("#s", "safety(\"t\", setup=\"s\")");
    let yes = [
        "#d <= 2.2", "#d < 2.3", "#d * 2 >= 3.6", "-#d < -1.7", "#d - #d < 0.5", "abs(#r.x) <= 1", "#r.x ^ 2 <= 1", "#r.x ^ 3 >= -1", "10 / #d > 4.5",
        "norm(#r) < 5.2", "norm(#r) >= 4", "max(#r) <= 5", "min([#d, 1]) == 1", "sum(#r) >= 3", "(2 * #r)[1] >= 8", "(#r + [1, 1, 1]).y >= 5", "#r * [0, 1, 0] >= 4",
        "#s >= 3", "#s / 2 > 1", "1 / #s < 0.4", "#d != 5", "[#d, 1] != [2, 7]", "len([#d, #d]) == 2", "is_num(1) && #d > 1", "#d > 3 || #d < 3", "let (x = #d) x + x < 5",
        "ceil(#d) <= 3", "round(#d) == 2", "sqrt(#d) < 1.5", "#d > 1 ? #d < 3 : false", "gap(\"t\", \"t\") > 1 || #d < 3", "thickness(\"t\") == 3",
        // 1e-9 apart counts as equal, as for the measured value
        "#d <= 2.1999999999",
    ];
    let no = ["#d > 2.2", "#d >= 2.3", "#s < 3", "#d == 7", "abs(#r.y) < 1", "!(#d < 3)", "#d > 3 && gap(\"t\", \"t\") > 1", "[#d] == [3]"];
    let open = [
        "#d < 2", "#d == 2", "#d != 2", "!(#d < 2)", "#d < 2 || #d > 2.1", "#r.x ^ 2 > 0", "#r.x * #r.x >= 0", "1 / #r.x > 0 || true", "#d - #d == 0", "#s <= 1000", "sin(#d) > 0", "#d % 1 >= 0",
        "str(#d) != \"2\"", "search(2, [#d]) == []", "sort([#d, 1])[0] == 1", "lookup(#d, [[0, 1], [9, 1]]) == 1", "is_unknown(#d < 2)", "is_num(#d)", "median([#d, #d, #d]) > 1",
        "min([#d, 9], skip_unknown=true) < 3", "gap(\"t\", \"t\") > 1", "[1, 2, 3][#d] > 0", "(#d < 2 ? 1 : 1) == 1", "len([for (i = [1 : 3]) if (#d < 2) i]) < 9", "[#r, 1] == [#r, 1]", "(-1) ^ #d < 2",
    ];
    for (list, want) in [(&yes[..], Some(true)), (&no[..], Some(false)), (&open[..], None)] {
        for c in list {
            // `1 / x > 0 || true` is true whatever x is: written out, it does not depend on it
            let want = if c.ends_with("|| true") { Some(true) } else { want };
            let s = ev(&format!("cube(1);\ncheck({});", words(c)));
            assert_eq!(s.prove_check(&s.checks[0], &Bands, "assembled"), want, "{c}");
        }
    }
}

#[test]
fn everything_a_check_could_read_is_asked_on_both_sides() {
    struct Log(std::sync::Mutex<Vec<&'static str>>);
    impl Host for Log {
        fn call(&self, c: &HostCall<'_>) -> HostReply {
            self.0.lock().unwrap().push(c.name);
            HostReply::Value(Value::Num(3.0))
        }
    }
    let s = ev("cube(1);\ncheck(thickness(\"t\") > 0 || (volume(\"t\") < 0 && !(abs(true ? 1 : gap(\"t\", \"t\")) > 9)));");
    let log = Log(Default::default());
    s.touch_check(&s.checks[0], &log, "assembled");
    let mut seen = log.0.into_inner().unwrap();
    seen.sort();
    seen.dedup();
    assert_eq!(seen, ["gap", "thickness", "volume"]);
}

#[test]
fn an_endless_safety_is_above_every_limit() {
    struct NoLoad;
    impl Host for NoLoad {
        fn call(&self, _: &HostCall<'_>) -> HostReply {
            HostReply::Value(Value::Num(f64::INFINITY))
        }
    }
    let s = ev("cube(1);\ncheck(safety(\"t\", setup=\"s\") > 2);\ncheck(safety(\"t\", setup=\"s\") <= 2);");
    assert_eq!(s.eval_check(&s.checks[0], &NoLoad).status, CheckStatus::Pass);
    assert_eq!(s.eval_check(&s.checks[1], &NoLoad).status, CheckStatus::Fail);
}

#[test]
fn a_number_repeated_from_the_table_changes_nothing() {
    let m = |more: &str| {
        let s = ev(&format!("$material = material(\"PA6-CF\", infill=40, walls=3{more});\npart(\"P\") cube(1);"));
        (**s.parts[0].material.as_ref().unwrap()).clone()
    };
    let table = m("");
    assert_eq!(table.g_z, 370.0);
    let same = m(", E=2500, E_z=1050");
    assert_eq!((same.e, same.e_z, same.g_z), (table.e, table.e_z, 370.0), "a repeated E keeps the shear stiffness");
    assert_eq!(m(", E=5000").g_z, 370.0, "stiffer along the layers says nothing about the shear between them");
    assert_eq!(m(", E=1250").g_z, 185.0, "softer is softer in shear too");
    assert_eq!(m(", E=1250, G_z=300").g_z, 300.0);
    assert_eq!(m(", S=40").overridden, ["S"]);
    // without a number of its own in the table it follows from E, repeated or not
    let petg = |more: &str| ev(&format!("part(\"P\", material=material(\"PETG\", infill=40, walls=3{more})) cube(1);")).parts[0].material.as_ref().unwrap().g_z;
    assert_eq!(petg(""), petg(", E=1500"));
}

#[test]
fn signatures_say_what_must_be_given() {
    assert!(signature("loads").unwrap().starts_with("loads(name, lasting, state=, grid=)"), "{:?}", signature("loads"));
    let order = |n: &str| signature(n).unwrap()[n.len()..].to_string();
    assert_eq!(order("fix"), order("rest"), "both take the places in one order");
    bad("loads(\"x\") { fix(\"Arm\", on=\"Wall\"); }", ErrorKind::Arguments, 1, &["has no lasting=", "\"sustained\""]);
}

// ---------- simulations in animations ----------

fn shots(list: &str) -> String {
    format!("{}\nanimation(\"showcase\") {{ {list} }}", setup(&format!("{HOLD}\nforce(\"Arm\", [0, 0, -5], on=\"Wall\");")))
}

/// (sim, show, exaggerate) of every shot.
fn shown(list: &str) -> Vec<(Option<String>, String, f64)> {
    ev(&design(&shots(list))).animations[0].shots.iter().map(|s| (s.sim.clone(), s.show.clone(), s.exaggerate)).collect()
}

#[test]
fn a_shot_shows_a_simulation_and_the_next_keeps_it() {
    let on = |show: &str, x: f64| (Some("shelf".to_string()), show.to_string(), x);
    let none = (None, "off".to_string(), 10.0);
    assert_eq!(shown("shot(); shot(2);"), [none.clone(), none.clone()]);
    assert_eq!(shown("shot(sim=\"shelf\"); shot(2);"), [on("strength", 10.0), on("strength", 10.0)]);
    assert_eq!(shown("shot(sim=\"shelf\", exaggerate=0); shot(3, exaggerate=25); shot(2); shot(3, exaggerate=0);"), [on("strength", 0.0), on("strength", 25.0), on("strength", 25.0), on("strength", 0.0)]);
    // naming the one that is on again changes nothing; from off or nothing it starts as strength
    assert_eq!(
        shown("shot(); shot(2, sim=\"shelf\", show=\"movement\", exaggerate=4); shot(2, sim=\"shelf\"); shot(2, show=\"off\"); shot(2, sim=\"shelf\"); shot(2, show=\"stress\"); shot(2, sim=\"\"); shot(2, sim=\"shelf\"); shot(2, sim=\"\");"),
        [none.clone(), on("movement", 4.0), on("movement", 4.0), on("off", 4.0), on("strength", 4.0), on("stress", 4.0), none.clone(), on("strength", 10.0), none]
    );
    // off, and no simulation, are the same picture
    assert_eq!(shown("shot(); shot(2, sim=\"shelf\"); shot(2, show=\"off\");").len(), 3);
}

#[test]
fn a_loop_ends_with_the_simulation_it_starts_with() {
    let jump = |list: &str, needles: &[&str]| {
        let line = design("").lines().count() as u32;
        expect_err(&design(&shots(list)), ErrorKind::Scene, line + 5, &[&["does not end where it starts"], needles].concat());
    };
    jump("shot(); shot(2, sim=\"shelf\");", &["show=\"off\""]);
    jump("shot(sim=\"shelf\", exaggerate=0); shot(2, exaggerate=10);", &["sim=\"shelf\", show=\"strength\", exaggerate=0"]);
    jump("shot(sim=\"shelf\"); shot(2, show=\"stress\");", &["show=\"strength\""]);
}

#[test]
fn a_shot_with_a_wrong_simulation_is_an_error_at_its_line() {
    let line = design("").lines().count() as u32 + 5;
    for (list, kind, needles) in [
        ("shot(sim=\"shelv\"); shot(2);", ErrorKind::Scene, &["shows simulation \"shelv\"", "the setups are \"shelf\""][..]),
        ("shot(sim=\"shelf\", show=\"heat\"); shot(2);", ErrorKind::Arguments, &["\"strength\", \"movement\" or \"stress\" of a loads()", "\"heat\""]),
        ("shot(show=\"stress\"); shot(2);", ErrorKind::Arguments, &["needs the simulation"]),
        ("shot(exaggerate=5); shot(2);", ErrorKind::Arguments, &["name one"]),
        ("shot(sim=\"shelf\", exaggerate=-1); shot(2);", ErrorKind::Type, &["exaggerate"]),
    ] {
        expect_err(&design(&shots(list)), kind, line, needles);
    }
    let e = "cube(1);\nanimation(\"a\") { shot(sim=\"x\"); shot(2); }";
    expect_err(e, ErrorKind::Scene, 2, &["the design has no loads(), flow() or lighten()"]);
}
