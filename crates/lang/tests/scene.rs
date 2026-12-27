//! Parts, joints, states, splits, checks, scans and measurement files.

mod common;
use common::*;
use reopenscad_lang::*;
use std::sync::Mutex;

/// A host with fixed answers that records what it was asked.
#[derive(Default)]
struct Mock {
    calls: Mutex<Vec<String>>,
}

impl Host for Mock {
    fn call(&self, c: &HostCall<'_>) -> HostReply {
        let shown: Vec<String> = c.args.0.iter().map(|(k, v)| format!("{k}={}", v.repr())).collect();
        self.calls.lock().unwrap().push(format!("{}({}) state={} check={}", c.name, shown.join(", "), c.state, c.in_check));
        match c.name {
            "gap" => match c.state {
                "open" => HostReply::ValueAt(Value::Num(0.05), [1.0, 2.0, 3.0]),
                _ => HostReply::Value(Value::Num(0.4)),
            },
            "thickness" => HostReply::ValueAt(Value::Num(1.2), [10.0, 0.0, 5.0]),
            "travel" => HostReply::Value(Value::Num(20.0)),
            "volume" => match c.args.str("part") {
                Some("Lid") => HostReply::Value(Value::Num(1000.0)),
                Some("Case") => HostReply::Value(Value::Num(5000.0)),
                other => HostReply::Error(format!("there is no part {other:?}")),
            },
            "bounds" => HostReply::Value(Value::list(vec![Value::vec3([0.0, 0.0, 0.0]), Value::vec3([80.0, 50.0, 30.0])])),
            "fit_circle" => match c.args.get("of") {
                Some(Value::Scan(_)) => HostReply::Value(Record::from_pairs(&[("d", Value::Num(23.45)), ("rms", Value::Num(0.02)), ("coverage", Value::Num(0.9))])),
                Some(Value::Str(_)) => HostReply::Value(Record::from_pairs(&[("d", Value::Num(23.4)), ("rms", Value::Num(0.0)), ("coverage", Value::Num(1.0))])),
                _ => HostReply::Unknown("no points".into()),
            },
            "ray" => HostReply::Value(Value::list(vec![Value::vec3([-40.0, 0.0, 0.0]), Value::vec3([40.5, 0.0, 0.0])])),
            "textmetrics" => HostReply::Value(Record::from_pairs(&[("size", Value::nums(vec![31.0, 10.0]))])),
            _ => HostReply::Unknown(format!("{} is not measured by the mock", c.name)),
        }
    }
}

fn ev_host(src: &str, host: &dyn Host) -> Scene {
    match evaluate_source("box.reopenscad", src, host, &EvalOptions::default()) {
        Ok(s) => s,
        Err(f) => panic!("unexpected error:\n{}", f.render_with_source()),
    }
}

const BOX: &str = r#"
wall = 2;
size = [80, 50, 30];
module case() difference() { cube(size); translate([wall, wall, wall]) cube(size - 2 * [wall, wall, 0]); }
module lid() translate([0, 0, size.z]) cube([size.x, size.y, wall]);
part("Case") case();
part("Lid", print = [180, 0, 0]) lid();
part("Sensor", ref = true) translate([10, 10, 5]) cube(5);
"#;

#[test]
fn parts() {
    let s = ev(BOX);
    assert_eq!(s.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["Case", "Lid", "Sensor"]);
    let lid = s.part("Lid").unwrap();
    assert_eq!(lid.print, Some([180.0, 0.0, 0.0]));
    assert!(!lid.reference && !lid.implicit);
    assert_eq!(lid.node.op, "translate");
    assert_eq!(s.source(lid.src).line, 7);
    assert!(s.part("Sensor").unwrap().reference);
    assert_eq!(s.part("Case").unwrap().print, None);
    // info: parameters and definitions with lines
    assert!(s.parameters.iter().any(|p| p.name == "wall" && p.span.line == 2));
    assert!(s.definitions.iter().any(|d| d.name == "lid" && d.kind == DefKind::Module && d.span.line == 5));
}

#[test]
fn part_rules() {
    expect_err("part(\"A\") cube(1);\npart(\"A\") sphere(1);", ErrorKind::Scene, 2, &["part \"A\" already exists", "first defined here   t.reopenscad:1"]);
    expect_err("part(\"A\") cube(1);\nsphere(1);", ErrorKind::Scene, 2, &["outside any part"]);
    expect_err("sphere(1);\n\npart(\"A\") cube(1);", ErrorKind::Scene, 1, &["outside any part"]);
    expect_err("part(\"A\") { cube(1); part(\"B\") sphere(1); }", ErrorKind::Scene, 1, &["inside", "part"]);
    expect_err("difference() {\n cube(5);\n part(\"A\") cube(1);\n}", ErrorKind::Scene, 3, &["part", "difference"]);
    expect_err("module m() part(\"A\") cube(1);\nunion() m();", ErrorKind::Scene, 1, &["part", "union"]);
    expect_err("part(\"\") cube(1);", ErrorKind::Scene, 1, &["a part needs a name"]);
    expect_err("part(\"A\");", ErrorKind::Arguments, 1, &["part"]);
    expect_err("part(\"A\") { }", ErrorKind::Arguments, 1, &["part() is empty"]);
    expect_err("part(\"A\", print = 90) cube(1);", ErrorKind::Type, 1, &["`print`"]);
    // a part may be placed with transforms and made in loops or modules
    let s = ev("module leg(i) part(str(\"Leg \", i)) cube(1);\nfor (i = [1:3]) translate([i * 10, 0, 0]) leg(i);");
    assert_eq!(s.parts.len(), 3);
    assert_eq!(s.parts[2].name, "Leg 3");
    assert_eq!(s.parts[2].node.op, "translate");
    assert_eq!(s.parts[2].node.args.vec3("v"), Some([30.0, 0.0, 0.0]));
    assert_eq!(s.parts[2].node.children[0].op, "cube");
    // a transform that makes copies cannot hold a part: the names would repeat
    expect_err("mirror([1, 0, 0], copy = true) part(\"A\") cube(1);", ErrorKind::Scene, 1, &["part"]);
    // a file with no part() is one part named after the file
    let s = ev("cube(1);\nsphere(1);");
    assert_eq!(s.parts.len(), 1);
    assert!(s.parts[0].implicit);
    assert_eq!(s.parts[0].node.op, "group");
    // a file that builds nothing has no parts
    assert!(ev("x = 1;").parts.is_empty());
}

#[test]
fn joints() {
    let src = format!(
        "{BOX}\ncorners = grid([2, 2], [70, 40]);\njoint(\"Lid screws\", at = corners) {{\n    add(\"Case\") cylinder(h = 12, d = 8);\n    cut(\"Case\") thread(d = 3, pitch = 0.5, h = 10, internal = true);\n    cut(\"Lid\")  translate([0, 0, 12]) cylinder(h = 5, d = 3.4);\n}}"
    );
    let s = ev(&src);
    assert_eq!(s.joints.len(), 1);
    let j = &s.joints[0];
    assert_eq!(j.name, "Lid screws");
    assert_eq!(j.at.len(), 4);
    assert_eq!(j.at[0].origin, [-35.0, -20.0, 0.0]);
    assert_eq!(j.ops.len(), 3);
    assert_eq!((j.ops[0].kind, j.ops[0].part.as_str(), j.ops[0].node.op), (JointOpKind::Add, "Case", "cylinder"));
    assert_eq!((j.ops[1].kind, j.ops[1].node.op), (JointOpKind::Cut, "thread"));
    assert_eq!((j.ops[2].part.as_str(), j.ops[2].node.op), ("Lid", "translate"));
    // the parts themselves are untouched: the host applies joints
    assert_eq!(s.part("Case").unwrap().node.op, "difference");

    // a joint without `at` sits at the origin
    let s = ev(&format!("{BOX}\njoint(\"Vent\") cut(\"Lid\") cylinder(h = 50, d = 3);"));
    assert_eq!(s.joints[0].at.len(), 1);
    assert_eq!(s.joints[0].at[0].origin, [0.0, 0.0, 0.0]);

    expect_err(&format!("{BOX}\njoint(\"J\") cut(\"Lidd\") cube(1);"), ErrorKind::Scene, 10, &["cut() in joint \"J\" names part \"Lidd\", which does not exist; did you mean `Lid`?"]);
    expect_err(&format!("{BOX}\njoint(\"J\") cut(\"Sensor\") cube(1);"), ErrorKind::Scene, 10, &["\"Sensor\", which is a `ref` part"]);
    expect_err(&format!("{BOX}\ncut(\"Lid\") cube(1);"), ErrorKind::Scene, 10, &["cut(\"Lid\") belongs directly inside a joint"]);
    expect_err(&format!("{BOX}\njoint(\"J\") cube(1);"), ErrorKind::Scene, 10, &["joint", "add", "cut"]);
    expect_err(&format!("{BOX}\njoint(\"J\") cut(\"Lid\") cube(1);\njoint(\"J\") cut(\"Lid\") cube(2);"), ErrorKind::Scene, 11, &["joint \"J\" already exists"]);
    expect_err(&format!("{BOX}\njoint(\"J\") cut(\"Lid\") part(\"X\") cube(1);"), ErrorKind::Scene, 10, &["part"]);
    // joints need parts
    expect_err("cube(1);\njoint(\"J\") cut(\"Lid\") cube(1);", ErrorKind::Scene, 2, &["names part \"Lid\", which does not exist"]);
    // the order of joints and parts in the file does not matter
    ev("joint(\"J\") cut(\"Lid\") cube(1);\npart(\"Lid\") cube(5);");
}

#[test]
fn states() {
    let src = format!(
        "{BOX}\naxis = frame([0, 50, 30], [0, 90, 0]);\nstate(\"open\")  move(\"Lid\", around = axis, angle = 110);\nstate(\"apart\") {{ move(\"Lid\", [0, 0, 40]); hide(\"Sensor\"); }}"
    );
    let s = ev(&src);
    assert_eq!(s.state_names(), vec!["assembled", "open", "apart"]);
    match &s.states[0].ops[0] {
        StateOp::Move { part, by, around, angle, .. } => {
            assert_eq!(part, "Lid");
            assert_eq!(*by, [0.0, 0.0, 0.0]);
            assert_eq!(around.as_ref().unwrap().origin, [0.0, 50.0, 30.0]);
            assert_eq!(*angle, 110.0);
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(&s.states[1].ops[0], StateOp::Move { by, around: None, .. } if *by == [0.0, 0.0, 40.0]));
    assert!(matches!(&s.states[1].ops[1], StateOp::Hide { part, .. } if part == "Sensor"));

    expect_err(&format!("{BOX}\nstate(\"open\") move(\"Lyd\", [0, 0, 1]);"), ErrorKind::Scene, 10, &["move() in state \"open\" names part \"Lyd\", which does not exist; did you mean `Lid`?"]);
    expect_err(&format!("{BOX}\nstate(\"assembled\") hide(\"Lid\");"), ErrorKind::Scene, 10, &["assembled"]);
    expect_err(&format!("{BOX}\nstate(\"a\") hide(\"Lid\");\nstate(\"a\") hide(\"Case\");"), ErrorKind::Scene, 11, &["state \"a\" already exists"]);
    expect_err(&format!("{BOX}\nmove(\"Lid\", [0, 0, 1]);"), ErrorKind::Scene, 10, &["move(\"Lid\") belongs inside a state"]);
    expect_err(&format!("{BOX}\nstate(\"a\") cube(1);"), ErrorKind::Scene, 10, &["state"]);
    expect_err(&format!("{BOX}\nstate(\"a\") move(\"Lid\");"), ErrorKind::Arguments, 10, &["move"]);
    expect_err(&format!("{BOX}\nstate(\"a\") move(\"Lid\", around = frame([0, 0, 0]));"), ErrorKind::Arguments, 10, &["angle"]);
    expect_err(&format!("{BOX}\ncheck(gap(\"Lid\", \"Case\") > 0, \"x\", state = \"opne\");\nstate(\"open\") hide(\"Lid\");"), ErrorKind::Scene, 10, &["check \"x\" names state \"opne\", which does not exist; did you mean `open`?"]);
}

#[test]
fn splits() {
    let s = ev("part(\"Body\") cube(100, center = true);\nsplit(\"Body\", at = frame([0, 0, 0], [0, 90, 0]), pins = 2, fit = 0.2,\n      print = [[0, 90, 0], [0, -90, 0]]);");
    assert_eq!(s.splits.len(), 1);
    let sp = &s.splits[0];
    assert_eq!((sp.part.as_str(), sp.at.len(), sp.pins, sp.fit), ("Body", 1, 2, 0.2));
    assert_eq!(sp.print, vec![[0.0, 90.0, 0.0], [0.0, -90.0, 0.0]]);
    // the frame's Z axis, the cut normal, now points along X
    assert!(approx(sp.at[0].z[0], 1.0));
    let s = ev("part(\"Body\") cube(100);\nsplit(\"Body\", at = [frame([0, 0, 30]), frame([0, 0, 60])]);");
    assert_eq!(s.splits[0].at.len(), 2);
    expect_err("part(\"Body\") cube(1);\nsplit(\"Bodi\", at = frame([0, 0, 0]));", ErrorKind::Scene, 2, &["split() names part \"Bodi\", which does not exist; did you mean `Body`?"]);
    expect_err("part(\"Body\") cube(1);\nsplit(\"Body\", at = frame([0, 0, 0]), print = [[0, 0, 0]]);", ErrorKind::Arguments, 2, &["print", "2 pieces"]);
    expect_err("part(\"Body\") cube(1);\nsplit(\"Body\", at = frame([0, 0, 0]));\nsplit(\"Body\", at = frame([0, 0, 1]));", ErrorKind::Scene, 3, &["part \"Body\" is already split"]);
    expect_err("part(\"Body\") cube(1);\npart(\"Body 1\") cube(1);\nsplit(\"Body\", at = frame([0, 0, 0]));", ErrorKind::Scene, 2, &["part \"Body 1\" has the name of a piece that split(\"Body\") makes"]);
    expect_err("part(\"S\", ref = true) cube(1);\nsplit(\"S\", at = frame([0, 0, 0]));", ErrorKind::Scene, 2, &["ref"]);
}

#[test]
fn checks_are_deferred_and_evaluated_with_a_host() {
    let src = format!(
        "{BOX}\nmin_wall = 1.6;\nstate(\"open\") move(\"Lid\", [0, 0, 40]);\ncheck(travel(\"Lid\", [0, 0, 20]) >= 20, \"lid lifts off\");\ncheck(thickness(\"Case\") >= min_wall, \"walls are printable\");\ncheck(gap(\"Lid\", \"Case\") >= 0.2, \"opens freely\", state = \"open\");\ncheck(gap(\"Lid\", \"Case\") >= 0.2);\ncheck(deviation(\"Case\", scan(\"case.stl\")) <= 0.3, \"matches the scan\");\ncheck(volume(\"Lid\") < volume(\"Case\") && wall == 2, \"lid is the small one\");"
    );
    let host = Mock::default();
    let s = ev_host(&src, &host);
    assert!(host.calls.lock().unwrap().is_empty(), "nothing is measured while the design is evaluated");
    assert_eq!(s.checks.len(), 6);
    let c = &s.checks;
    assert_eq!((c[0].message.as_str(), c[0].state.as_str(), s.source(c[0].src).line), ("lid lifts off", "assembled", 12));
    assert_eq!(c[2].state, "open");
    assert_eq!(c[3].message, "gap(\"Lid\", \"Case\") >= 0.2", "without a message the condition is shown");
    assert_eq!(c[1].text, "thickness(\"Case\") >= min_wall");

    let o = s.eval_check(&c[0], &host);
    assert_eq!(o.status, CheckStatus::Pass);
    let o = s.eval_check(&c[1], &host);
    assert_eq!(o.status, CheckStatus::Fail);
    assert_eq!(o.detail, "thickness 1.2 < 1.6");
    assert_eq!(o.at, Some([10.0, 0.0, 5.0]));
    let o = s.eval_check(&c[2], &host);
    assert_eq!((o.status, o.detail.as_str(), o.at), (CheckStatus::Fail, "gap 0.05 < 0.2", Some([1.0, 2.0, 3.0])));
    assert_eq!(s.eval_check(&c[3], &host).status, CheckStatus::Pass);
    let o = s.eval_check(&c[4], &host);
    assert_eq!(o.status, CheckStatus::Unknown);
    assert!(o.detail.contains("deviation is not measured by the mock"), "{}", o.detail);
    assert_eq!(s.eval_check(&c[5], &host).status, CheckStatus::Pass);

    let calls = host.calls.lock().unwrap().clone();
    assert_eq!(calls[0], "travel(part=\"Lid\", path=[0, 0, 20]) state=assembled check=true");
    assert!(calls.iter().any(|c| c == "gap(a=\"Lid\", b=\"Case\") state=open check=true"), "{calls:?}");

    // with no host, every measurement is unknown and never a pass
    for ch in &s.checks {
        assert_eq!(s.eval_check(ch, &NoHost).status, CheckStatus::Unknown, "{}", ch.message);
    }
}

#[test]
fn check_conditions_see_their_scope() {
    // the condition is saved with the variables where it was written, loops included
    let host = Mock::default();
    let s = ev_host("part(\"Lid\") cube(1);\npart(\"Case\") cube(2);\nmodule limits(part_name, most) check(volume(part_name) <= most, str(part_name, \" is light\"));\nfor (p = [[\"Lid\", 2000], [\"Case\", 2000]]) limits(p[0], p[1]);", &host);
    assert_eq!(s.checks.len(), 2);
    assert_eq!(s.checks[1].message, "Case is light");
    assert_eq!(s.eval_check(&s.checks[0], &host).status, CheckStatus::Pass);
    let o = s.eval_check(&s.checks[1], &host);
    assert_eq!((o.status, o.detail.as_str()), (CheckStatus::Fail, "volume 5000 > 2000"));
}

#[test]
fn check_errors() {
    // measuring built geometry in the design itself would be circular
    expect_err(&format!("{BOX}\nlid_h = bounds(\"Lid\")[1].z;"), ErrorKind::Scene, 10, &["`bounds` measures finished parts", "only inside check(...)", "cannot feed back"]);
    expect_err(&format!("{BOX}\ncube(volume(\"Lid\"));"), ErrorKind::Scene, 10, &["`volume` measures finished parts"]);
    expect_err("check();", ErrorKind::Arguments, 1, &["check() needs a condition"]);
    expect_err("part(\"A\") cube(1);\ncheck(1 < 2, 5);", ErrorKind::Type, 2, &["`message`"]);
    // a check whose condition is wrong reports it when evaluated
    let host = Mock::default();
    let s = ev_host("part(\"A\") cube(1);\ncheck(volume(\"B\") > 1, \"b\");\ncheck(volume(\"A\"), \"not a condition\");\ncheck(volum(\"A\") > 1, \"typo\");\ncheck(gap(\"A\") > 1, \"args\");", &host);
    let o = s.eval_check(&s.checks[0], &host);
    assert_eq!(o.status, CheckStatus::Unknown);
    assert!(o.error.as_ref().unwrap().message.contains("there is no part"), "{:?}", o.error);
    let o = s.eval_check(&s.checks[1], &host);
    assert!(o.error.is_some(), "volume(\"A\") errors in the mock: {o:?}");
    let o = s.eval_check(&s.checks[2], &host);
    assert!(o.error.as_ref().unwrap().message.contains("unknown function `volum`; did you mean `volume`?"));
    assert_eq!(o.error.as_ref().unwrap().span.line, 4);
    let o = s.eval_check(&s.checks[3], &host);
    assert!(o.error.as_ref().unwrap().message.contains("gap() needs `b`"), "{:?}", o.error);
    // geometry cannot be built inside a check
    let s = ev_host("part(\"A\") cube(1);\nfunction f() = 1;\ncheck(f() == 1, \"ok\");", &host);
    assert_eq!(s.eval_check(&s.checks[0], &host).status, CheckStatus::Pass);
}

#[test]
fn scans_tie_dimensions_to_evidence() {
    let src = "raw  = scan(\"vat.stl\", rotate = [0.4, 0, 91.2], move = [-12.1, 3, 0]);\npost = fit_circle(raw, z = 40, in = [[105, 80], [135, 110]]);\npost_d = 23.4;\ncheck(abs(post_d - post.d) <= 0.1, \"post diameter\");\ncheck(abs(post_d - post.d) <= 0.01, \"post diameter, strict\");\ncheck(post.rms < 0.05 && post.coverage > 0.5, \"fit quality\");\npart(\"Scan\", ref = true) show(raw);\npart(\"Vat\") cylinder(h = 40, d = post_d);";
    let host = Mock::default();
    let s = ev_host(src, &host);
    // scan queries run during the design: a scan does not change during a build
    let calls = host.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].starts_with("fit_circle(of=scan(\"vat.stl\"") && calls[0].contains("z=40") && calls[0].ends_with("check=false"), "{}", calls[0]);
    match s.global("raw").unwrap() {
        Value::Scan(sc) => {
            assert_eq!(sc.file, "vat.stl");
            assert_eq!(sc.rotate, [0.4, 0.0, 91.2]);
            assert_eq!(sc.translate, [-12.1, 3.0, 0.0]);
        }
        v => panic!("{v:?}"),
    }
    assert_eq!(s.eval_check(&s.checks[0], &host).status, CheckStatus::Pass);
    let o = s.eval_check(&s.checks[1], &host);
    assert_eq!(o.status, CheckStatus::Fail);
    assert_eq!(s.eval_check(&s.checks[2], &host).status, CheckStatus::Pass);

    // missing scan: the value is unknown, the check is unknown, the design still builds
    let s = ev(src);
    assert!(s.global("post").unwrap().is_unknown());
    assert_eq!(s.eval_check(&s.checks[0], &NoHost).status, CheckStatus::Unknown);
    assert_eq!(s.parts.len(), 2);
    // a part name is not a scan outside checks
    expect_err("part(\"Vat\") cube(1);\nx = fit_circle(\"Vat\", z = 1);", ErrorKind::Scene, 2, &["part name", "checks"]);
    expect_err("x = fit_circle(5);", ErrorKind::Type, 1, &["fit_circle", "scan"]);
    // fits also take a list of points
    ev("x = fit_circle([[0, 0], [1, 0], [0, 1]]);");
}

#[test]
fn text_metrics_come_from_the_host() {
    let host = Mock::default();
    let s = ev_host("m = textmetrics(\"Hello\", size = 10);\nw = m.size.x;\nsquare([w, 2]);", &host);
    assert_eq!(s.global("w"), Some(Value::Num(31.0)));
    expect_err("m = textmetrics(\"Hello\");\nsquare([m.size.x, 2]);", ErrorKind::Unknown, 2, &["square: `size` depends on an unknown value"]);
}

#[test]
fn measurement_files() {
    let design = "raw = scan(\"vat.stl\");\nmodule vat() cylinder(h = 30, d = 80);\npart(\"Vat\") vat();";
    let measure = "function width(t, z) = median([for (y = [-80:40:80])\n    let (h = ray(t, [-200, y, z], [1, 0, 0])) if (len(h) > 1) h[len(h)-1].x - h[0].x]);\n\nfor (z = [5, 15, 28])\n    row(str(\"body width at z=\", z), scan = width(raw, z), model = width(\"Vat\", z));\necho(\"done\");";
    let loader = MemLoader::new().with("vat.reopenscad", design).with("vat.measure.reopenscad", measure);
    assert_eq!(measure_path_for("vat.reopenscad"), "vat.measure.reopenscad");
    assert_eq!(measure_path_for("dir/vat.reopenscad"), "dir/vat.measure.reopenscad");
    let host = Mock::default();
    let s = evaluate("vat.reopenscad", &loader, &host, &EvalOptions::default()).unwrap();
    let m = s.measure("vat.measure.reopenscad", &loader, &host).unwrap();
    assert_eq!(m.rows.len(), 3);
    assert_eq!(m.rows[0].label, "body width at z=5");
    assert_eq!(m.rows[0].cells, vec![("scan".to_string(), Value::Num(80.5)), ("model".to_string(), Value::Num(80.5))]);
    assert_eq!(m.rows[2].span.line, 5);
    assert_eq!(m.echoes[0].text, "done");
    let calls = host.calls.lock().unwrap().clone();
    assert!(calls.iter().any(|c| c.starts_with("ray(of=\"Vat\"") && c.ends_with("check=true")), "{calls:?}");

    // without a host the cells are unknown, not errors
    let m = s.measure("vat.measure.reopenscad", &loader, &NoHost).unwrap();
    assert!(m.rows[0].cells[0].1.is_unknown());

    // a measurement file builds no geometry, and its errors name it
    let l2 = loader.clone().with("bad.measure.reopenscad", "row(\"a\", x = 1);\ncube(1);");
    let f = s.measure("bad.measure.reopenscad", &l2, &host).unwrap_err();
    assert_eq!(f.diagnostic.kind, ErrorKind::Scene);
    assert!(f.render().contains("bad.measure.reopenscad:2"), "{}", f.render());
    let l3 = loader.clone().with("bad.measure.reopenscad", "row(\"a\", x = widht(raw, 1));");
    assert!(s.measure("bad.measure.reopenscad", &l3, &host).unwrap_err().render().contains("unknown function `widht`"));
    let l4 = loader.clone().with("bad.measure.reopenscad", "row(1, x = 1);");
    assert!(s.measure("bad.measure.reopenscad", &l4, &host).unwrap_err().render().contains("label must be a string"));
    assert_eq!(s.measure("none.measure.reopenscad", &loader, &host).unwrap_err().diagnostic.kind, ErrorKind::Io);
    // row() outside a measurement file
    expect_err("row(\"a\", x = 1);", ErrorKind::Scene, 1, &["measurement file"]);
}

#[test]
fn command_line_expressions() {
    let host = Mock::default();
    let s = ev_host(&format!("{BOX}\nstate(\"open\") move(\"Lid\", [0, 0, 40]);\nfunction inner() = size.x - 2 * wall;"), &host);
    assert_eq!(s.eval_expr("inner() + 1", &host, "").unwrap(), Value::Num(77.0));
    assert_eq!(s.eval_expr("gap(\"Lid\", \"Case\")", &host, "open").unwrap(), Value::Num(0.05));
    assert_eq!(s.eval_expr("gap(\"Lid\", \"Case\")", &host, "").unwrap(), Value::Num(0.4));
    assert_eq!(s.eval_expr("bounds(\"Case\")[1]", &host, "").unwrap().repr(), "[80, 50, 30]");
    assert!(s.eval_expr("gap(\"Lid\", \"Case\")", &NoHost, "").unwrap().is_unknown());
    let f = s.eval_expr("siz.x", &host, "").unwrap_err();
    assert!(f.render().contains("unknown name `siz`; did you mean `size`?"), "{}", f.render());
    assert_eq!(s.eval_expr("1 +", &host, "").unwrap_err().diagnostic.kind, ErrorKind::Syntax);
}

#[test]
fn host_errors_are_shown_as_the_host_wrote_them() {
    let host = Mock::default();
    let s = ev_host("part(\"A\") cube(1);\ncheck(volume(\"B\") > 1, \"b\");", &host);
    let o = s.eval_check(&s.checks[0], &host);
    assert_eq!(o.error.as_ref().unwrap().message, "there is no part Some(\"B\")", "no prefix added");
    assert_eq!(fmt_short(1.23456789), "1.2346");
    assert_eq!(fmt_short(20.0), "20");
}

#[test]
fn pivots_and_travel_paths_are_validated() {
    let host = Mock::default();
    let s = ev_host(BOX, &host);
    let run = |e: &str| s.eval_expr(e, &host, "").map_err(|f| f.diagnostic.message);
    // `about` is the pivot of gap(rotate=) and the axis point of travel(turn=)
    run("gap(\"Lid\", \"Case\", rotate = [0, 0, 5], about = [40, 25, 30])").unwrap();
    run("gap(\"Lid\", \"Case\", rotate = [0, 0, 5], about = frame([40, 25, 30]))").unwrap();
    run("travel(\"Lid\", [0, 0, 10], turn = 36, about = [40, 25, 0])").unwrap();
    let calls = host.calls.lock().unwrap().clone();
    assert!(calls[0].contains("rotate=[0, 0, 5], about=[40, 25, 30]"), "{}", calls[0]);
    assert!(calls[2].contains("turn=36, about=[40, 25, 0]"), "{}", calls[2]);
    assert!(run("gap(\"Lid\", \"Case\", about = [0, 0, 0])").unwrap_err().contains("`about=` is the pivot for `rotate=`"));
    assert!(run("gap(\"Lid\", \"Case\", rotate = [0, 0, 5], about = 3)").unwrap_err().contains("`about` must be a point [x, y, z] or a frame"));
    assert!(run("travel(\"Lid\", [0, 0, 10], about = [0, 0, 0])").unwrap_err().contains("`about=` is the pivot for `turn=`"));
    // a polyline with turn= is refused; each alone is fine
    run("travel(\"Lid\", [[0, 0, 0], [0, 0, 10], [5, 0, 10]])").unwrap();
    let e = run("travel(\"Lid\", [[0, 0, 0], [0, 0, 10], [5, 0, 10]], turn = 36)").unwrap_err();
    assert!(e.contains("`turn=` works with one straight move"), "{e}");
    assert!(run("travel(\"Lid\")").unwrap_err().contains("travel needs a `path`"));
    assert!(run("travel(\"Lid\", 5)").unwrap_err().contains("`path` must be a vector"));
    assert!(run("travel(\"Lid\", [0, 0, 5], around = frame([0, 0, 0]), angle = 30)").unwrap_err().contains("not both"));
    assert!(run("travel(\"Lid\", around = frame([0, 0, 0]))").unwrap_err().contains("needs both"));
    run("travel(\"Lid\", around = frame([0, 0, 0]), angle = 90)").unwrap();
    assert!(run("textmetrics(\"a\", language = \"en\")").unwrap_err().contains("not supported yet"));
}

#[test]
fn scan_queries_are_validated() {
    let host = Mock::default();
    let s = ev_host(&format!("{BOX}\nraw = scan(\"vat.stl\");"), &host);
    let run = |e: &str| s.eval_expr(e, &host, "").map_err(|f| f.diagnostic.message);
    // fit_rrect(side=): default "outer"
    run("fit_rrect(raw, z = 10)").unwrap();
    run("fit_rrect(raw, z = 10, side = \"inner\")").unwrap();
    run("fit_cylinder(raw, cone = true)").unwrap();
    run("fit_patch(raw, 8)").unwrap();
    run("fit_patch(raw, [8, 6], in = [[0, 0, 0], [10, 10, 10]])").unwrap();
    let calls = host.calls.lock().unwrap().clone();
    assert!(calls[0].contains("side=\"outer\""), "{}", calls[0]);
    assert!(calls[1].contains("side=\"inner\""), "{}", calls[1]);
    assert!(calls[2].contains("cone=true"), "{}", calls[2]);
    assert!(calls[4].contains("n=[8, 6]"), "{}", calls[4]);
    let e = run("fit_rrect(raw, z = 10, side = \"iner\")").unwrap_err();
    assert!(e.contains("`side` must be one of \"outer\", \"inner\", \"all\"") && e.contains("did you mean `inner`?"), "{e}");
    assert!(run("fit_patch(raw, 1)").unwrap_err().contains("`n` must be a whole number of 2 or more, or [nx, ny]"));
    assert!(run("fit_patch(raw, [4, 4, 4])").unwrap_err().contains("[nx, ny]"));
    // point lists: flat fits take 2D points, the others 3D
    run("fit_circle([[0, 0], [1, 0], [0, 1]])").unwrap();
    run("fit_plane([[0, 0, 0], [1, 0, 0], [0, 1, 0]])").unwrap();
    for f in ["fit_circle", "fit_rrect", "fit_poly", "fit_line"] {
        let e = run(&format!("{f}([[0, 0, 0], [1, 0, 0], [0, 1, 0]])")).unwrap_err();
        assert!(e.contains(&format!("{f}: a point list must hold [x, y] points here, but these are 3D")), "{e}");
    }
    for f in ["fit_plane", "fit_cylinder", "fit_patch"] {
        let e = run(&format!("{f}([[0, 0], [1, 0], [0, 1]])")).unwrap_err();
        assert!(e.contains(&format!("{f}: a point list must hold [x, y, z] points here, but these are 2D")), "{e}");
    }
    // in= is a 2D or a 3D box on every query
    for q in ["section(raw, z = 1, in = B)", "points(raw, in = B)", "ray(raw, [0, 0, 0], [1, 0, 0], in = B)", "heights(raw, in = B)", "fit_line(raw, z = 1, in = B)", "fit_plane(raw, in = B)", "fit_circle(raw, z = 1, in = B)", "fit_cylinder(raw, in = B)", "fit_rrect(raw, z = 1, in = B)", "fit_poly(raw, z = 1, in = B)", "fit_patch(raw, in = B)", "deviation(\"Case\", raw, in = B)"] {
        run(&q.replace("B", "[[0, 0], [10, 10]]")).unwrap_or_else(|e| panic!("{q}: {e}"));
        run(&q.replace("B", "[[0, 0, 0], [10, 10, 10]]")).unwrap_or_else(|e| panic!("{q}: {e}"));
        let e = run(&q.replace("B", "[0, 0, 10, 10]")).unwrap_err();
        assert!(e.contains("`in` must be a box [[x0, y0], [x1, y1]] or [[x0, y0, z0], [x1, y1, z1]]"), "{q}: {e}");
    }
    // deviation takes one part name or a list of names
    run("deviation(\"Case\", raw)").unwrap();
    run("deviation([\"Case\", \"Lid\"], raw, p = 99)").unwrap();
    assert!(run("deviation(5, raw)").unwrap_err().contains("`parts` must be a part name or a list of part names"));
    assert!(run("deviation([\"Case\", 3], raw)").unwrap_err().contains("`parts` must be"));
    assert!(run("deviation(\"Case\", \"Lid\")").unwrap_err().contains("`scan` must be a scan"));
}

/// A host whose heights() grid has holes.
struct Holes;
impl Host for Holes {
    fn call(&self, c: &HostCall<'_>) -> HostReply {
        match c.name {
            "heights" => HostReply::Value(Value::List(std::sync::Arc::new(vec![
                Value::List(std::sync::Arc::new(vec![Value::Num(1.0), Value::unknown("no scan here"), Value::Num(3.0)])),
                Value::nums(vec![5.0, 7.0, 9.0]),
            ]))),
            _ => HostReply::Unknown("not measured".into()),
        }
    }
}

#[test]
fn statistics_do_not_silently_skip_unknown_cells() {
    let s = ev_host("raw = scan(\"top.stl\");\ngrid = heights(raw, step = 5);\nrow0 = grid[0];\ncube(1);", &Holes);
    let run = |e: &str| s.eval_expr(e, &Holes, "").unwrap_or_else(|f| panic!("{}", f.render()));
    // the default: an unknown cell makes the statistic unknown, and says how to skip
    for e in ["median(row0)", "mean(row0)", "percentile(row0, 95)", "stddev(row0)", "median(grid)"] {
        match run(e) {
            Value::Unknown(r) => assert!(r.contains("no scan here") && r.contains("skip_unknown=true"), "{e}: {r}"),
            v => panic!("{e} gave {}", v.describe()),
        }
    }
    // skip_unknown=true leaves the holes out; a grid is one flat sample
    assert_eq!(run("median(row0, skip_unknown = true)"), Value::Num(2.0));
    assert_eq!(run("mean(row0, skip_unknown = true)"), Value::Num(2.0));
    assert_eq!(run("median(grid, skip_unknown = true)"), Value::Num(5.0));
    assert_eq!(run("mean(grid, skip_unknown = true)"), Value::Num(5.0));
    assert_eq!(run("percentile(grid, 100, skip_unknown = true)"), Value::Num(9.0));
    assert!(matches!(run("stddev(grid, skip_unknown = true)"), Value::Num(n) if (n - 10f64.sqrt()).abs() < 1e-12));
    // a complete row needs nothing special, and a single cell can be tested
    assert_eq!(run("median(grid[1])"), Value::Num(7.0));
    assert_eq!(run("is_unknown(grid[0][1])"), Value::Bool(true));
    assert_eq!(run("[for (r = grid, c = r) if (!is_unknown(c)) c]").repr(), "[1, 3, 5, 7, 9]");
    assert!(run("median([grid[0][1]], skip_unknown = true)").is_unknown(), "nothing known is still unknown");
    assert!(s.eval_expr("median(row0, skip_unknown = 1)", &Holes, "").unwrap_err().render().contains("`skip_unknown` must be true or false"));
}

#[test]
fn frames_and_rotate_turn_in_the_same_order() {
    // frame(origin, rotate) and rotate([x, y, z]) both turn about X, then Y, then Z
    let s = ev("f = frame([0, 0, 0], [30, 40, 50]);\nrotate([30, 40, 50]) cube(1);");
    let m = s.parts[0].node.matrix().unwrap();
    let f = s.global("f").unwrap();
    let f = f.as_frame().unwrap();
    for i in 0..3 {
        assert!((m[i][0] - f.x[i]).abs() < 1e-12 && (m[i][1] - f.y[i]).abs() < 1e-12 && (m[i][2] - f.z[i]).abs() < 1e-12);
    }
    // X first: [90, 0, 90] sends +Y to +Z (about X), and then +Z stays (about Z)
    let p = ev("p = apply(frame([0, 0, 0], [90, 0, 90]), [0, 1, 0]);").global("p").unwrap();
    let p = p.as_nums().unwrap().to_vec();
    assert!(p[0].abs() < 1e-12 && p[1].abs() < 1e-12 && (p[2] - 1.0).abs() < 1e-12, "{p:?}");
}

/// A host that reports both sides of a measurement.
struct Marks;
impl Host for Marks {
    fn call(&self, c: &HostCall<'_>) -> HostReply {
        match c.name {
            "gap" => HostReply::ValueMarks(
                Value::Num(0.05),
                vec![Mark::on([1.0, 2.0, 3.0], "Lid").labelled("closest point"), Mark::on([1.0, 2.0, 2.95], "Case").labelled("closest point")],
            ),
            "travel" => HostReply::ValueMarks(Value::Num(4.0), vec![Mark::on([0.0, 0.0, 9.0], "Case").labelled("contact")]),
            "thickness" => HostReply::ValueAt(Value::Num(1.2), [7.0, 0.0, 0.0]),
            "volume" => HostReply::ValueMarks(Value::Num(10.0), Vec::new()),
            _ => HostReply::Unknown("not measured".into()),
        }
    }
}

#[test]
fn check_outcomes_carry_every_mark() {
    let s = ev_host(&format!("{BOX}\ncheck(gap(\"Lid\", \"Case\") >= 0.2, \"gap\");\ncheck(travel(\"Lid\", [0, 0, 20]) >= 20, \"travel\");\ncheck(thickness(\"Case\") >= 1.6, \"walls\");\ncheck(volume(\"Lid\") > 1, \"volume\");\ncheck(overlap(\"Lid\", \"Case\") == 0, \"unknown\");"), &Marks);
    let o = s.eval_check(&s.checks[0], &Marks);
    assert_eq!(o.status, CheckStatus::Fail);
    assert_eq!(o.at, Some([1.0, 2.0, 3.0]), "`at` stays the first mark");
    assert_eq!(o.marks.len(), 2);
    assert_eq!((o.marks[0].part.as_deref(), o.marks[1].part.as_deref()), (Some("Lid"), Some("Case")));
    assert_eq!(o.marks[1].at, [1.0, 2.0, 2.95]);
    assert_eq!(o.marks[0].label.as_deref(), Some("closest point"));
    let o = s.eval_check(&s.checks[1], &Marks);
    assert_eq!((o.marks.len(), o.marks[0].part.as_deref(), o.marks[0].label.as_deref()), (1, Some("Case"), Some("contact")));
    // the old one-point reply is one mark without names
    let o = s.eval_check(&s.checks[2], &Marks);
    assert_eq!(o.at, Some([7.0, 0.0, 0.0]));
    assert_eq!(o.marks, vec![Mark::new([7.0, 0.0, 0.0])]);
    let o = s.eval_check(&s.checks[3], &Marks);
    assert!(o.at.is_none() && o.marks.is_empty() && o.status == CheckStatus::Pass);
    let o = s.eval_check(&s.checks[4], &Marks);
    assert!(o.marks.is_empty() && o.status == CheckStatus::Unknown);
}

#[test]
fn min_and_max_take_skip_unknown() {
    let s = ev_host("raw = scan(\"top.stl\");\ngrid = heights(raw, step = 5);\nrow0 = grid[0];\ncube(1);", &Holes);
    let run = |e: &str| s.eval_expr(e, &Holes, "").unwrap_or_else(|f| panic!("{}", f.render()));
    for e in ["min(row0)", "max(row0)", "max(1, row0[1], 3)", "min(grid)"] {
        match run(e) {
            Value::Unknown(r) => assert!(r.contains("no scan here") && r.contains("skip_unknown=true"), "{e}: {r}"),
            v => panic!("{e} gave {}", v.describe()),
        }
    }
    assert_eq!(run("min(row0, skip_unknown = true)"), Value::Num(1.0));
    assert_eq!(run("max(row0, skip_unknown = true)"), Value::Num(3.0));
    assert_eq!(run("max(grid, skip_unknown = true)"), Value::Num(9.0));
    assert_eq!(run("min(grid, skip_unknown = true)"), Value::Num(1.0));
    assert_eq!(run("max(2, row0[1], 4, skip_unknown = true)"), Value::Num(4.0));
    assert_eq!(run("max(2, 7, skip_unknown = false)"), Value::Num(7.0));
    assert!(run("min([row0[1]], skip_unknown = true)").is_unknown(), "nothing known is still unknown");
    assert!(s.eval_expr("min(row0, skip_unknown = 1)", &Holes, "").unwrap_err().render().contains("`skip_unknown` must be true or false"));
    assert!(s.eval_expr("min(1, 2, other = 1)", &Holes, "").unwrap_err().render().contains("not named arguments"));
    assert!(s.eval_expr("min(grid)", &NoHost, "").is_ok());
    assert!(s.eval_expr("min([[1, 2], [3, 4]])", &Holes, "").unwrap_err().render().contains("takes numbers"));
}

#[test]
fn an_empty_state_is_the_assembled_arrangement() {
    let s = ev("part(\"A\") cube(1);\nstate(\"closed\") { }\nstate(\"shut\");\nstate(\"open\") move(\"A\", [0, 0, 5]);\ncheck(true, \"fine\", state = \"closed\");");
    let names: Vec<&str> = s.states.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["closed", "shut", "open"]);
    assert!(s.states[0].ops.is_empty() && s.states[1].ops.is_empty() && s.states[2].ops.len() == 1);
    // other blocks still need their children
    expect_err("part(\"A\") { }", ErrorKind::Arguments, 1, &["part() is empty"]);
    expect_err("part(\"A\") cube(1);\nstate(\"closed\") { }\nstate(\"closed\") { }", ErrorKind::Scene, 3, &["already exists"]);
}

struct Pieces;
impl Host for Pieces {
    fn call(&self, c: &HostCall<'_>) -> HostReply {
        let rec = |pairs: &[(&str, Value)]| Record::from_pairs(pairs);
        match c.name {
            "bodies" => HostReply::Value(Value::List(std::sync::Arc::new(vec![rec(&[("volume", Value::Num(8.0)), ("bounds", Value::Undef), ("triangles", Value::Num(12.0))])]))),
            "overhangs" => {
                assert_eq!(c.args.num("angle"), if c.args.get("angle").is_some() { Some(60.0) } else { None });
                HostReply::Value(Value::List(std::sync::Arc::new(vec![
                    rec(&[("area", Value::Num(40.0)), ("angle", Value::Num(90.0)), ("position", Value::vec3([1.0, 2.0, 3.0]))]),
                    rec(&[("area", Value::Num(4.0)), ("angle", Value::Num(50.0)), ("position", Value::vec3([0.0, 0.0, 1.0]))]),
                ])))
            }
            _ => HostReply::Unknown("not measured".into()),
        }
    }
}

#[test]
fn bodies_and_overhangs_are_measuring_functions() {
    let s = ev_host(
        "part(\"Lid\") cube(2);\ncheck(len(bodies(\"Lid\")) == 1, \"lid is one piece\");\ncheck(len(overhangs(\"Lid\")) == 0, \"prints without support\");\ncheck(overhangs(\"Lid\", angle = 60)[0].area < 50, \"small\");",
        &Pieces,
    );
    let status: Vec<String> = s.checks.iter().map(|c| format!("{:?}", s.eval_check(c, &Pieces).status)).collect();
    assert_eq!(status, vec!["Pass", "Fail", "Pass"]);
    assert_eq!(s.eval_expr("bodies(\"Lid\")[0].volume", &Pieces, "").unwrap(), Value::Num(8.0));
    assert_eq!(s.eval_expr("overhangs(\"Lid\")[0].position.z", &Pieces, "").unwrap(), Value::Num(3.0));
    // without a host the answer is unknown, and in the design they are refused
    let s = ev("part(\"Lid\") cube(2);\ncheck(len(bodies(\"Lid\")) == 1, \"lid is one piece\");");
    assert_eq!(s.eval_check(&s.checks[0], &NoHost).status, CheckStatus::Unknown);
    expect_err("n = len(bodies(\"Lid\"));\ncube(n);", ErrorKind::Scene, 1, &["`bodies` measures finished parts"]);
    assert!(s.eval_expr("overhangs(\"Lid\", 45, 3)", &Pieces, "").unwrap_err().render().contains("overhangs"));
    assert_eq!(signature("bodies").unwrap(), "bodies(part)");
    assert_eq!(signature("overhangs").unwrap(), "overhangs(part, angle=)");
    assert!(help("overhang").unwrap().contains("regions") && help("overhang").unwrap().contains("overhangs()"));
}

struct Tilt;
impl Host for Tilt {
    fn call(&self, c: &HostCall<'_>) -> HostReply {
        match c.name {
            // deviation is smallest when the scan is turned by 3 degrees about X
            "deviation" => match c.args.get("scan") {
                Some(Value::Scan(s)) => HostReply::Value(Value::Num(0.1 + (s.rotate[0] - 3.0).powi(2))),
                _ => HostReply::Error("no scan".into()),
            },
            "ray" => HostReply::Value(Value::List(std::sync::Arc::new(Vec::new()))),
            "points" => HostReply::Value(Value::mat(3, vec![1.0, 2.0, 3.0])),
            _ => HostReply::Unknown("not measured".into()),
        }
    }
}

#[test]
fn minimize_may_measure_in_measurement_files_and_expressions() {
    let design = "part(\"Vat\") cube(10);";
    let measure = "fit = minimize(function(a) deviation(\"Vat\", scan(\"vat.stl\", rotate = [a, 0, 0])), 0, step = 1, tol = 1e-6);\nrow(\"tilt\", angle = fit.x, left = fit.value);";
    let loader = MemLoader::new().with("vat.reopenscad", design).with("vat.measure.reopenscad", measure);
    let s = evaluate("vat.reopenscad", &loader, &Tilt, &EvalOptions::default()).unwrap();
    let m = s.measure("vat.measure.reopenscad", &loader, &Tilt).unwrap_or_else(|f| panic!("{}", f.render_with_source()));
    let cell = |i: usize| match &m.rows[0].cells[i].1 {
        Value::Num(n) => *n,
        v => panic!("{}", v.describe()),
    };
    assert!((cell(0) - 3.0).abs() < 1e-3 && (cell(1) - 0.1).abs() < 1e-6, "{:?}", m.rows[0].cells);
    // on the command line too
    let v = s.eval_expr("minimize(function(a) deviation(\"Vat\", scan(\"vat.stl\", rotate = [a, 0, 0])), 0, step = 1).x", &Tilt, "").unwrap_or_else(|f| panic!("{}", f.render()));
    assert!(matches!(v, Value::Num(n) if (n - 3.0).abs() < 1e-3), "{}", v.repr());
    // a measurement that cannot be made makes the result unknown instead of stopping
    let v = s.eval_expr("minimize(function(a) deviation(\"Vat\", scan(\"vat.stl\", rotate = [a, 0, 0])), 0)", &NoHost, "").unwrap_or_else(|f| panic!("{}", f.render()));
    assert!(v.is_unknown(), "{}", v.repr());
    // in the design it stays forbidden: built geometry cannot feed back
    expect_err("m = minimize(function(a) deviation(\"Vat\", scan(\"vat.stl\", rotate = [a, 0, 0])), 0);\npart(\"Vat\") cube(m.x);", ErrorKind::Scene, 1, &["`deviation` measures finished parts"]);
    assert!(help("minimize").unwrap().contains("measurement"));
}

#[test]
fn a_missing_element_of_a_measured_list_is_unknown_where_measurements_are_read() {
    let design = "raw = scan(\"vat.stl\");\npart(\"Vat\") cube(10);";
    let measure = "hits = ray(raw, [0, 0, 50], [0, 0, -1]);\nfirst = hits[0];\nrow(\"direct\", z = ray(raw, [0, 0, 50], [0, 0, -1])[0].z, n = len(hits));\nrow(\"by name\", z = hits[0].z, later = first);\nrow(\"points\", p = points(raw)[0], q = points(raw)[1]);";
    let loader = MemLoader::new().with("vat.reopenscad", design).with("vat.measure.reopenscad", measure);
    let s = evaluate("vat.reopenscad", &loader, &Tilt, &EvalOptions::default()).unwrap();
    let m = s.measure("vat.measure.reopenscad", &loader, &Tilt).unwrap_or_else(|f| panic!("{}", f.render_with_source()));
    let reason = |v: &Value| match v {
        Value::Unknown(r) => r.to_string(),
        v => panic!("{}", v.describe()),
    };
    let r = reason(&m.rows[0].cells[0].1);
    assert!(r.contains("index 0 is outside the list ray() returned, which is empty"), "{r}");
    assert_eq!(m.rows[0].cells[1].1, Value::Num(0.0));
    assert!(reason(&m.rows[1].cells[0].1).contains("ray() returned"));
    assert!(reason(&m.rows[1].cells[1].1).contains("ray() returned"));
    assert_eq!(m.rows[2].cells[0].1.repr(), "[1, 2, 3]");
    assert!(reason(&m.rows[2].cells[1].1).contains("index 1 is outside the list points() returned, which has 1 element"));
    // check conditions and command-line expressions
    let s = evaluate_source("t.reopenscad", "raw = scan(\"vat.stl\");\npart(\"Vat\") cube(10);\ncheck(ray(raw, [0, 0, 50], [0, 0, -1])[0].z > 5, \"floor\");", &Tilt, &EvalOptions::default()).unwrap();
    let o = s.eval_check(&s.checks[0], &Tilt);
    assert_eq!(o.status, CheckStatus::Unknown);
    assert!(o.detail.contains("ray() returned") && o.error.is_none(), "{o:?}");
    assert!(s.eval_expr("ray(raw, [0, 0, 50], [0, 0, -1])[0]", &Tilt, "").unwrap().is_unknown());
    // a list the program made itself is still an error there
    assert!(s.eval_expr("[for (h = ray(raw, [0, 0, 50], [0, 0, -1])) h.z][0]", &Tilt, "").unwrap_err().render().contains("index 0 is outside the list, which is empty"));
    // and in the design a missing hit stops the build
    let f = evaluate_source("t.reopenscad", "raw = scan(\"vat.stl\");\nz = ray(raw, [0, 0, 50], [0, 0, -1])[0].z;\ncube(z);", &Tilt, &EvalOptions::default()).unwrap_err();
    assert_eq!(f.diagnostic.kind, ErrorKind::Index);
    assert!(f.render().contains("index 0 is outside the list, which is empty"), "{}", f.render());
}

#[test]
fn newer_scan_queries_check_their_arguments() {
    let host = Mock::default();
    let s = ev_host("raw = scan(\"vat.stl\");\npart(\"Vat\") cube(10);", &host);
    let run = |e: &str| s.eval_expr(e, &host, "").map_err(|f| f.render());
    let bad = |e: &str, needle: &str| {
        let m = run(e).unwrap_err();
        assert!(m.contains(needle), "{e}: {m}");
    };
    // accepted shapes reach the host with the exact names
    for e in [
        "profile(raw, [0, 0], [10, 0])",
        "profile(raw, [0, 0, 5], [10, 0, 5], step = 0.5)",
        "profile(\"Vat\", from = [0, 0], to = [10, 0])",
        "fit_corner(raw, 5, in = [[0, 0], [10, 10]])",
        "fit_corner([[0, 0], [1, 0.2], [2, 1]])",
        "fit_rrect(raw, z = 5, sides = [\"+x\", \"-y\"], corners = [\"+x+y\"])",
        "features(raw)",
        "features(raw, in = [[0, 0, 0], [10, 10, 10]], kind = \"hole\")",
        "features(\"Vat\", kind = \"round\")",
        "deviation(\"Vat\", raw, beyond = 0.3)",
        "deviation(\"Vat\", raw, beyond = [0.2, 0.5])",
    ] {
        run(e).unwrap_or_else(|m| panic!("{e}: {m}"));
    }
    let calls = host.calls.lock().unwrap().join("\n");
    for needle in ["profile(of=scan(", "from=[0, 0, 5], to=[10, 0, 5], step=0.5", "fit_corner(of=", "sides=[\"+x\", \"-y\"], corners=[\"+x+y\"]", "kind=\"hole\"", "beyond=[0.2, 0.5]"] {
        assert!(calls.contains(needle), "`{needle}` not in:\n{calls}");
    }
    bad("profile(raw, [0, 0], [10, 0, 0])", "`from` has 2 coordinates and `to` has 3");
    bad("profile(raw, [0, 0], [0, 0])", "the same point");
    bad("profile(raw, 5, [0, 0])", "`from` must be a point");
    bad("profile(raw, [0, 0], [1, 0], step = 0)", "step");
    bad("profile(5, [0, 0], [1, 0])", "must be a scan, a list of points or a part name");
    bad("fit_corner([[0, 0, 0], [1, 0, 0], [2, 1, 0]])", "must hold [x, y] points here");
    bad("fit_corner(raw, in = [1, 2])", "`in` must be a box");
    bad("fit_rrect(raw, sides = [\"+z\"])", "`sides` holds \"+z\"; the names are \"+x\", \"-x\", \"+y\", \"-y\"");
    bad("fit_rrect(raw, sides = \"+x\")", "`sides` must be a list like [\"+x\", \"-y\"]");
    bad("fit_rrect(raw, corners = [\"+y+x\"])", "`corners` holds \"+y+x\"");
    bad("features(raw, kind = \"holes\")", "did you mean `hole`");
    bad("features(raw, in = 3)", "`in` must be a box");
    bad("deviation(\"Vat\", raw, beyond = -1)", "`beyond` must be a distance in mm greater than 0");
    // in the design they take scans, not part names
    expect_err("f = features(\"Vat\");\ncube(1);", ErrorKind::Scene, 1, &["a part name works here only in checks and measurement files"]);
    ev_host("raw = scan(\"vat.stl\");\nf = features(raw, kind = \"plane\");\np = profile(raw, [0, 0], [5, 0]);\ncube(1);", &host);
    for n in ["profile", "fit_corner", "features"] {
        assert!(help(n).is_some() && signature(n).is_some());
    }
    assert!(help("fit_corner").unwrap().contains("`.center`") && help("fit_rrect").unwrap().contains("`.center`") && help("fit_circle").unwrap().contains("`.center`"));
}

#[test]
fn a_module_used_as_a_value_says_how_to_write_it() {
    let f = expect_err("rim = [[0, 0], [9, 0], [9, 9], [0, 9]];\npolygon(band(rim, -1, -2));", ErrorKind::UnknownName, 2, &["`band` is a module, not a function", "Write it as a statement, `band(...);`"]);
    assert!(!f.render().is_empty());
    assert!(help("band").unwrap().contains("written as a statement"));
    ev("rim = [[0, 0], [9, 0], [9, 9], [0, 9]];\nlinear_extrude(2) band(rim, -1, -3);");
}

#[test]
fn a_module_of_a_call_result_is_a_statement() {
    // `f(...).m();` reads as `let (it = f(...)) it.m();`, alone and as a child
    let src = "component peg(d) { module body() cylinder(h=5, d=d); }\npeg(3).body();\ntranslate([5, 0, 0]) peg(4).body();\ndifference() { cube(10); peg(2).body(); }\n";
    let s = ev(src);
    let same = ev("component peg(d) { module body() cylinder(h=5, d=d); }\np = peg(3); p.body();\nq = peg(4); translate([5, 0, 0]) q.body();\nr = peg(2); difference() { cube(10); r.body(); }\n");
    let ops = |s: &Scene| {
        let mut out = Vec::new();
        for p in &s.parts {
            p.node.walk(&mut |n| out.push(n.op));
        }
        out
    };
    assert_eq!(ops(&s), ops(&same));
    assert!(ops(&s).iter().filter(|o| **o == "cylinder").count() == 3, "{:?}", ops(&s));
    // a plain call followed by something else is still a mistake, said as before
    expect_err("cube(1) cube(2).x;", ErrorKind::Syntax, 1, &[]);
}

#[test]
fn checks_compare_numbers_with_a_tolerance_and_show_what_differs() {
    let s = ev("a = 0.8 + 18.4;\ncheck(20 - a >= 0.8, \"exact limit\");\ncheck(20 - a == 0.8, \"equal\");\ncheck(20 - a != 0.8, \"not different\");\ncheck(20 - a > 0.8, \"not more\");\ncheck(0.79996 >= 0.8, \"really less\");\ncheck(1e-15 < 1e-6, \"small\");\ncheck(1 > 2 && 3 > 4, \"both\");\ncheck(1 < 2 && 3 > 4, \"second\");\ncheck(1 > 2 || 3 > 4, \"neither\");\ncheck(0.80000001 <= 0.8, \"more digits\");\n");
    let got: Vec<(CheckStatus, String)> = s.checks.iter().map(|c| s.eval_check(c, &NoHost)).map(|o| (o.status, o.detail)).collect();
    use CheckStatus::{Fail, Pass};
    let want = [
        (Pass, "0.8 >= 0.8"),
        (Pass, "0.8 == 0.8"),
        (Fail, "0.8 == 0.8"),
        (Fail, "0.8 <= 0.8"),
        (Fail, "0.79996 < 0.8"),
        (Pass, "1e-15 < 1e-6"),
        (Fail, "1 <= 2; 3 <= 4"),
        (Fail, "3 <= 4"),
        (Fail, "1 <= 2; 3 <= 4"),
        (Fail, "0.80000001 > 0.8"),
    ];
    for (k, (g, w)) in got.iter().zip(want).enumerate() {
        assert_eq!((g.0, g.1.as_str()), w, "check {k}");
    }
}
