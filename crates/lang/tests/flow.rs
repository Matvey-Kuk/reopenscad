//! `flow()` setups: syntax, validation, what lands in the scene.
mod common;
use common::*;
use reopenscad_lang::*;

const PARTS: &str = "part(\"Case\") cube([100, 80, 40]);\npart(\"Chip\", material=material(\"X\", k=5, max_temp=90, E=2000, nu=0.3, S=30, density=1)) translate([120, 0, 0]) cube(10);\n";

fn design(rest: &str) -> String {
    format!("{PARTS}{rest}")
}
fn bad(rest: &str, kind: ErrorKind, line: u32, needles: &[&str]) {
    expect_err(&design(rest), kind, line + 2, needles);
}
fn flow(body: &str) -> String {
    format!("flow(\"air\") {{\n{body}\n}}")
}

#[test]
fn a_full_flow_lands_in_the_scene() {
    let s = ev(&design(
        "state(\"open\") move(\"Case\", [0, 0, 5]);\nflow(\"air\", in=[[200, 100, 90], [-50, -20, -30]], state=\"open\", ambient=25, grid=1.5) {\n  fan(\"in\", at=frame([0, 40, 20], [0, 90, 0]), type=\"40x10\");\n  fan(\"b\", at=frame([0, 0, 0]), size=[10, 20], curve=[[0, 30], [5, 20], [9, 0]]);\n  fan(\"c\", at=frame([0, 0, 0]), d=30, free=9, pressure=12);\n  fan(\"d\", at=frame([0, 0, 0]), d=30, rate=4);\n  inlet(\"e\", at=frame([0, 0, 0]), d=30, speed=2);\n  inlet(\"f\", at=frame([0, 0, 0]), d=30, rate=7);\n  outlet(\"g\", at=frame([0, 0, 0]), d=30);\n  gate(\"h\", at=frame([0, 0, 0]), d=30);\n  probe(\"p\", at=[1, 2, 3]);\n  heat(\"Chip\", watts=5);\n  ignore(\"Case\");\n  gravity();\n}",
    ));
    let f = s.flow("air").unwrap();
    assert_eq!((f.state.as_str(), f.ambient, f.grid, f.gravity, f.wind), ("open", 25.0, Some(1.5), true, None));
    assert_eq!(f.area, Some(([-50.0, -20.0, -30.0], [200.0, 100.0, 90.0])), "corners in any order");
    assert_eq!(f.openings.iter().map(|o| o.verb()).collect::<Vec<_>>(), ["fan", "fan", "fan", "fan", "inlet", "inlet", "outlet", "gate"]);
    assert_eq!(f.openings[0].kind, OpeningKind::Fan { curve: vec![[0.0, 18.0], [8.5, 0.0]], typical: Some("40x10") });
    assert_eq!(f.openings[0].patch, Patch::Disc { d: 38.0, hub: 20.0 });
    assert_eq!(f.openings[1].patch, Patch::Rect { size: [10.0, 20.0] });
    assert_eq!(f.openings[2].kind, OpeningKind::Fan { curve: vec![[0.0, 12.0], [9.0, 0.0]], typical: None });
    assert_eq!((&f.openings[3].kind, &f.openings[4].kind), (&OpeningKind::FanRate(4.0), &OpeningKind::InletSpeed(2.0)));
    assert_eq!((f.probes[0].name.as_str(), f.probes[0].at), ("p", [1.0, 2.0, 3.0]));
    assert_eq!((f.heat[0].0.as_str(), f.heat[0].1, f.ignore[0].0.as_str()), ("Chip", 5.0, "Case"));
    // the names stay free outside a setup
    assert_eq!(ev("module fan() cube(3);\nfan();").parts[0].node.op, "cube");
}

#[test]
fn flow_errors_say_what_to_write() {
    use ErrorKind::*;
    let at = "at=frame([0, 0, 0])";
    bad(&flow(&format!("fan(\"f\", {at}, d=30);")), Arguments, 2, &["in one way", "type=\"40x10\""]);
    bad(&flow(&format!("fan(\"f\", {at}, type=\"40x11\");")), Arguments, 2, &["no typical fan \"40x11\"", "40x10"]);
    bad(&flow(&format!("fan(\"f\", {at}, d=30, free=3);")), Arguments, 2, &["in one way"]);
    bad(&flow(&format!("fan(\"f\", {at}, d=30, curve=[[0, 3], [4, 5]]);")), Arguments, 2, &["falls from point to point"]);
    bad(&flow(&format!("fan(\"f\", {at}, d=30, curve=[[1, 3], [4, 0]]);")), Arguments, 2, &["starts at 0 m3/h"]);
    bad(&flow(&format!("fan(\"f\", {at}, d=30, hub=30, rate=3);")), Arguments, 2, &["hub (30 mm)"]);
    bad(&flow(&format!("inlet(\"f\", {at}, d=30);")), Arguments, 2, &["rate= in m3/h", "speed= in m/s"]);
    bad(&flow(&format!("gate(\"f\", {at});")), Arguments, 2, &["how large"]);
    bad(&flow(&format!("gate(\"f\", {at}, d=5);\nprobe(\"f\", at=[0, 0, 0]);")), Scene, 3, &["already has something named \"f\""]);
    bad(&flow("wind([0, 0, 0]);"), Arguments, 2, &["blows nowhere"]);
    bad(&flow("wind([0, 0, 120]);"), Arguments, 2, &["m/s"]);
    bad(&flow("wind([0, 0, 1]); heat(\"Chop\", watts=3);"), Scene, 2, &["Chop", "did you mean `Chip`?"]);
    bad(&flow("wind([0, 0, 1]); probe(\"Chip\", at=[0, 0, 0]);"), Scene, 2, &["name of a part"]);
    bad(&flow("wind([0, 0, 1]); cube(3);"), Scene, 2, &["cube"]);
    bad("wind([0, 0, 1]);", Scene, 1, &["belongs inside a flow() block"]);
    bad(&format!("translate([0, 0, 5]) {}", flow("wind([0, 0, 1]);")), Scene, 1, &["has no effect"]);
    bad(&format!("{}\n{}", flow("wind([0, 0, 1]);"), flow("wind([0, 0, 1]);")), Scene, 4, &["already exists"]);
    bad(&format!("loads(\"air\", lasting=\"short\") {{ fix(\"Chip\", on=\"Case\"); gravity(); }}\n{}", flow("wind([0, 0, 1]);")), Scene, 2, &["already the name of a loads()"]);
    // nothing would move
    let f = fails(&design(&flow("probe(\"p\", at=[0, 0, 0]);")));
    assert!(f.render().contains("moves"), "{}", f.render());
}

#[test]
fn shots_show_flows_in_their_own_words() {
    let with = |shots: &str, heat: &str| design(&format!("{}\nanimation(\"a\") {{\n{shots}\n}}", flow(&format!("wind([5, 0, 0]);{heat}"))));
    let s = ev(&with("shot(sim=\"air\"); shot(2, show=\"speed\"); shot(2, show=\"pressure\"); shot(2, show=\"streamlines\");", ""));
    let shows: Vec<&str> = s.animations[0].shots.iter().map(|x| x.show.as_str()).collect();
    assert_eq!(shows, ["streamlines", "speed", "pressure", "streamlines"]);
    expect_err(&with("shot(sim=\"air\", show=\"stress\"); shot(2);", ""), ErrorKind::Arguments, 7, &["\"stress\" of flow \"air\"", "\"streamlines\", \"speed\""]);
    expect_err(&with("shot(sim=\"air\", show=\"temperature\"); shot(2);", ""), ErrorKind::Arguments, 7, &["no heat()"]);
    ev(&with("shot(sim=\"air\", show=\"temperature\"); shot(2);", "heat(\"Chip\", watts=1);"));
}
