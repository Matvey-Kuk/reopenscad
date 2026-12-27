//! Struts, blends and a part drawn over what `lighten()` suggests: what lands in the scene.
mod common;
use common::*;
use reopenscad_lang::*;

const ARM: &str = "part(\"Arm\", print=[90, 0, 0]) cube([60, 4, 20]);\nloads(\"tip\", lasting=\"short\") { fix(\"Arm\", in=[[0, 0, 0], [0, 4, 20]]); force(\"Arm\", [0, 0, -30], in=[[55, 0, 20], [60, 4, 20]]); }\n";

#[test]
fn within_makes_a_hidden_part_with_its_own_loads() {
    let s = ev(&format!("{ARM}state(\"up\") move(\"Arm\", [0, 0, 5]);\nlighten(\"Arm\", setup=\"tip\", to=0.4) {{\n  within() cube([60, 12, 24]);\n  clear() cube([5, 5, 5]);\n}}\n"));
    let l = &s.lightens[0];
    assert_eq!((l.name.as_str(), l.part.as_str(), l.over.as_deref(), &l.setups[..]), ("lighten Arm", "Arm, suggested", Some("Arm"), &["tip, suggested".to_string()][..]));
    let p = s.part("Arm, suggested").unwrap();
    assert!(p.hidden && !p.reference && p.print == Some([90.0, 0.0, 0.0]));
    // what stays clear is taken out of the solid
    assert_eq!((p.node.op, p.node.children.len()), ("difference", 2));
    assert_eq!(s.setup("tip").unwrap().part, "Arm");
    assert_eq!(s.setup("tip, suggested").unwrap().part, "Arm, suggested");
    assert_eq!(s.states[0].ops.len(), 2, "it moves with the drawn part");
}

#[test]
fn a_design_without_within_is_as_before() {
    let s = ev(&format!("{ARM}lighten(\"Arm\", setup=\"tip\", to=0.4) {{}}\n"));
    assert!(s.parts.len() == 1 && s.loads.len() == 1 && s.lightens[0].over.is_none());
}

#[test]
fn strut_and_blend_check_their_arguments() {
    ev("blend(r=2) { strut([[0, 0, 0], [10, 0, 0], [20, 0, 5]], d=[4, 3, 4], wide=10); cube(5); }");
    for (src, say) in [
        ("strut([[0, 0, 0]], d=4);", "at least 2 points"),
        ("strut([[0, 0, 0], [10, 0, 0]], d=[4, 3, 4]);", "3 sizes for 2 points"),
        ("strut([[0, 0, 0], [10, 0, 0]], d=0);", "above 0"),
        ("strut([[0, 0, 0], [10, 0, 0]], d=4, across=[0, 1, 0]);", "give `wide`"),
    ] {
        expect_err(src, if say.contains("`wide`") { ErrorKind::Arguments } else { ErrorKind::Type }, 1, &[say]);
    }
}

#[test]
fn a_module_or_a_loop_in_a_blend_puts_out_several_solids() {
    let kids = |body: &str| {
        let s = ev(&format!("module two() {{ cube(5); translate([4, 0, 0]) cube(3); }}\npart(\"A\") blend(r=1) {{ sphere(d=4); {body} }}\n"));
        s.part("A").unwrap().node.children.len()
    };
    assert_eq!(kids("two();"), 3);
    assert_eq!(kids("translate([1, 2, 3]) two();"), 3);
    assert_eq!(kids("for (x = [0, 5, 10]) translate([x, 0, 0]) cube(2);"), 4);
    assert_eq!(kids("union() two();"), 2);
    assert_eq!(kids("difference() { two(); cube(1); }"), 2);
}

#[test]
fn a_thickest_member_is_at_least_twice_the_thinnest() {
    let s = ev(&format!("{ARM}lighten(\"Arm\", setup=\"tip\", to=0.1, min=3, max=6) {{}}\n"));
    assert_eq!((s.lightens[0].min, s.lightens[0].max), (Some(3.0), Some(6.0)));
    assert_eq!(ev(&format!("{ARM}lighten(\"Arm\", setup=\"tip\", to=0.1) {{}}\n")).lightens[0].max, None);
    expect_err(&format!("{ARM}lighten(\"Arm\", setup=\"tip\", to=0.1, min=3, max=5) {{}}\n"), ErrorKind::Arguments, 3, &["at least twice `min`", "6 mm or more with min=3, got 5"]);
}
