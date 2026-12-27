//! `split`, export of pieces, GLB and STEP, and `check --printer`.

mod common;
use common::*;

const BODY: &str = r#"part("Body") difference() { cube([60, 40, 30]); translate([8, 8, 8]) cube([44, 24, 30]); }
part("Lid") translate([0, 0, 31]) cube([60, 40, 2]);
split("Body", at=frame([30, 0, 0], [0, 90, 0]), pins=2, fit=0.2);
check(gap("Lid", "Body") >= 0.5, "lid clears");
check(volume("Body") == 60*40*30 - 44*24*22, "checks see the whole body");
"#;

#[test]
fn split_makes_pieces_that_are_listed_and_exported() {
    let d = Dir::new("split");
    let f = d.write("b.reopenscad", BODY);
    let o = run(&["check", &f]);
    assert_eq!((o.code, o.answer().as_str()), (0, "PASS  2 parts, 2 of 2 checks passed"), "{}", o.show());

    let o = run(&["info", &f]);
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert_eq!(lines[2], "  Body   b.reopenscad:1");
    assert!(lines[3].starts_with("    Body 1  piece: ") && lines[3].contains("2 pegs") && lines[3].ends_with("b.reopenscad:3"), "{}", o.show());
    assert!(lines[4].starts_with("    Body 2  piece: 30.0 × 40.0 × 30.0 mm, 2 holes"), "{}", o.show());
    let j = run(&["info", &f, "--json"]).stdout;
    assert!(j.contains("\"pieces\":[{\"name\":\"Body 1\"") && j.contains("{\"name\":\"Body 2\",\"bounds\":[[30,0,0],[60,40,30]]") && j.contains("\"name\":\"Lid\",\"ref\":false,\"implicit\":false,\"hidden\":false,\"assembly\":[],\"print\":null,\"dimension\":3,\"nodes\":2,\"pieces\":[]"), "{j}");

    // every format takes the pieces, not the whole body
    let o = run(&["export", &f, "-o", &d.path("out.stl")]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.starts_with("WROTE  3 files") && o.stdout.contains("out-Body_1.stl: binary STL, Body 1, ") && o.stdout.contains("out-Body_2.stl") && o.stdout.contains("out-Lid.stl"), "{}", o.show());
    assert!(d.exists("out-Body_1.stl") && d.exists("out-Body_2.stl") && !d.exists("out-Body.stl"));
    // the two pieces are the body, less the play around the pins
    let v = |name: &str| {
        let b = std::fs::read(d.0.join(name)).unwrap();
        let n = u32::from_le_bytes(b[80..84].try_into().unwrap()) as usize;
        let mut vol = 0.0f64;
        for t in 0..n {
            let at = 84 + 50 * t + 12;
            let p: Vec<[f64; 3]> = (0..3).map(|k| [0, 1, 2].map(|c| f32::from_le_bytes(b[at + 12 * k + 4 * c..at + 12 * k + 4 * c + 4].try_into().unwrap()) as f64)).collect();
            vol += p[0][0] * (p[1][1] * p[2][2] - p[1][2] * p[2][1]) - p[0][1] * (p[1][0] * p[2][2] - p[1][2] * p[2][0]) + p[0][2] * (p[1][0] * p[2][1] - p[1][1] * p[2][0]);
        }
        vol / 6.0
    };
    let (v1, v2) = (v("out-Body_1.stl"), v("out-Body_2.stl"));
    let whole = 60.0 * 40.0 * 30.0 - 44.0 * 24.0 * 22.0;
    assert!(v1 > whole / 2.0 && v2 < whole / 2.0 && (v1 + v2 - whole).abs() < 30.0 && v1 + v2 < whole, "{v1} + {v2} against {whole}");

    let o = run(&["export", &f, "-o", &d.path("one.stl"), "--part", "Body 2"]);
    assert!(o.stdout.starts_with("WROTE  ") && o.stdout.contains("one.stl: binary STL, Body 2, "), "{}", o.show());
    let o = run(&["export", &f, "-o", &d.path("body.3mf"), "--part", "Body"]);
    assert!(o.stdout.contains("body.3mf: 3MF, Body 1 + Body 2, "), "{}", o.show());

    // print= per piece, in order
    let g = d.write("c.reopenscad", &BODY.replace("fit=0.2", "fit=0.2, print=[[0, 90, 0], [0, -90, 0]]"));
    let o = run(&["info", &g]);
    assert!(o.stdout.contains("2 pegs, print=[0, 90, 0]") && o.stdout.contains("2 holes, print=[0, -90, 0]"), "{}", o.show());
    let o = run(&["export", &g, "-o", &d.path("c.stl"), "--part", "Body 2", "--json"]);
    assert!(o.stdout.contains("\"size\":[30,40,30]"), "{}", o.stdout);
    let o = run(&["export", &g, "-o", &d.path("c1.stl"), "--part", "Body 1", "--json"]);
    assert!(o.stdout.contains("\"parts\":[\"Body 1\"]") && json_num(&o.stdout, "triangles").unwrap() > 100.0, "{}", o.stdout);
}

#[test]
fn a_split_that_cannot_be_made_fails_the_build() {
    let d = Dir::new("split-bad");
    let f = d.write("thin.reopenscad", "part(\"Thin\") cube([60, 40, 1]);\nsplit(\"Thin\", at=frame([30, 0, 0], [0, 90, 0]), pins=2);\n");
    let o = run(&["check", &f]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("split of \"Thin\"") && o.stdout.contains("no room for 2 pins") && o.stdout.contains("thin.reopenscad:2"), "{}", o.show());
    let o = run(&["export", &f, "-o", &d.path("x.stl")]);
    assert_eq!(o.code, 2);
    assert!(!d.exists("x.stl"));
    let o = run(&["info", &f]);
    assert!(o.code == 0 && o.stdout.contains("    pieces  unknown: the part did not build"), "{}", o.show());
}

#[test]
fn glb_and_step_are_written_and_say_what_they_are() {
    let d = Dir::new("exchange");
    let f = d.write("b.reopenscad", "part(\"Box\") color(\"red\") cube([20, 10, 5]);\npart(\"Rod\", print=[90, 0, 0]) translate([40, 0, 0]) cylinder(d=6, h=20);\n");
    let o = run(&["export", &f, "-o", &d.path("b.glb")]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.starts_with("WROTE  ") && o.stdout.contains("b.glb: GLB (binary glTF 2.0, triangles with part colours), Box + Rod, "), "{}", o.show());
    let glb = std::fs::read(d.0.join("b.glb")).unwrap();
    assert_eq!((&glb[..4], u32::from_le_bytes(glb[4..8].try_into().unwrap()), u32::from_le_bytes(glb[8..12].try_into().unwrap()) as usize), (&b"glTF"[..], 2, glb.len()));
    let chunk = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let json = String::from_utf8_lossy(&glb[20..20 + chunk]).to_string();
    assert!(json.contains("\"Box\"") && json.contains("\"Rod\"") && json.contains("\"asset\""), "{json}");

    let o = run(&["export", &f, "-o", &d.path("b.step")]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.contains("b.step: STEP AP214 (one solid per part; flat faces are true planes, curves stay faceted), Box + Rod, "), "{}", o.show());
    let step = std::fs::read_to_string(d.0.join("b.step")).unwrap();
    assert!(step.starts_with("ISO-10303-21;") && step.trim_end().ends_with("END-ISO-10303-21;") && step.contains("MANIFOLD_SOLID_BREP") && step.contains("'Box'") && step.contains("'Rod'"), "{}", &step[..400]);
    // a box is six planes, not twelve triangles
    let g = d.write("box.reopenscad", "part(\"Box\") cube([20, 10, 5]);\n");
    assert_eq!(run(&["export", &g, "-o", &d.path("box.stp")]).code, 0);
    let step = std::fs::read_to_string(d.0.join("box.stp")).unwrap();
    assert_eq!(step.matches("ADVANCED_FACE(").count(), 6, "true flat faces");
    // the same refusals as the other formats
    let h = d.write("fail.reopenscad", "part(\"A\") cube(5);\ncheck(volume(\"A\") > 1000, \"big\");\n");
    let o = run(&["export", &h, "-o", &d.path("no.step")]);
    assert_eq!(o.code, 1);
    assert!(o.stdout.starts_with("REFUSED") && !d.exists("no.step"));
    assert_eq!(run(&["export", &g, "-o", &d.path("x.obj")]).code, 3);
}

/// A folder laid out like a slicer's profiles, with hand-written machines.
fn slicer(d: &Dir) -> String {
    let m = d.0.join("slicer/BBL/machine");
    std::fs::create_dir_all(&m).unwrap();
    std::fs::create_dir_all(d.0.join("slicer/BBL/process")).unwrap();
    std::fs::create_dir_all(d.0.join("slicer/BBL/filament")).unwrap();
    let w = |name: &str, text: &str| std::fs::write(m.join(name), text).unwrap();
    w("fdm_common.json", r#"{"type":"machine","name":"fdm_common","printable_height":"250","bed_exclude_area":[]}"#);
    w("Test Mini 0.4 nozzle.json", r#"{"type":"machine","name":"Test Mini 0.4 nozzle","inherits":"fdm_common","printable_area":["0x0","180x0","180x180","0x180"],"printable_height":"180"}"#);
    w("Test Mini 0.8 nozzle.json", r#"{"type":"machine","name":"Test Mini 0.8 nozzle","inherits":"Test Mini 0.4 nozzle"}"#);
    w("Test Mini.json", r#"{"type":"machine_model","name":"Test Mini","nozzle_diameter":"0.4;0.8"}"#);
    // two nozzles: 325 and 325 wide, 25 apart; what both reach is 300 x 320
    w("Test Duo 0.4 nozzle.json", r#"{"type":"machine","name":"Test Duo 0.4 nozzle","inherits":"fdm_common","printable_area":["0x0","350x0","350x320","0x320"],"printable_height":"325","extruder_printable_area":["0x0,325x0,325x320,0x320","25x0,350x0,350x320,25x320"],"extruder_printable_height":["320","325"],"wrapping_exclude_area":["145x310","256x310","256x326","145x326"]}"#);
    // a corner the purge line owns
    w("Test Corner 0.4 nozzle.json", r#"{"type":"machine","name":"Test Corner 0.4 nozzle","inherits":"fdm_common","printable_area":["0x0","256x0","256x256","0x256"],"bed_exclude_area":["0x0","18x0","18x28","0x28"]}"#);
    w("Test Broken 0.4 nozzle.json", r#"{"type":"machine","name":"Test Broken 0.4 nozzle","inherits":"nothing there"}"#);
    std::fs::write(d.0.join("slicer/BBL/process/0.20mm Standard @Test Mini.json"), r#"{"type":"process","compatible_printers":["Test Mini 0.4 nozzle"]}"#).unwrap();
    std::fs::write(d.0.join("slicer/BBL/filament/Generic PLA @Test Mini.json"), r#"{"type":"filament","compatible_printers":["Test Mini 0.4 nozzle"]}"#).unwrap();
    std::fs::write(d.0.join("slicer/Vendor.ini"), "[printer:*common*]\nbed_shape = 0x0,250x0,250x210,0x210\nmax_print_height = 210\n\n[printer:Ini Printer MK9]\ninherits = *common*\nmax_print_height = 220\n").unwrap();
    d.0.join("slicer").to_string_lossy().to_string()
}

fn check_on(d: &Dir, dirs: &str, name: &str, text: &str, printer: &[&str]) -> Out {
    let f = d.write(name, text);
    let mut args = vec!["check", f.as_str()];
    args.extend(printer);
    run_env(&args, &[("REOPENSCAD_SLICER_DIRS", dirs)])
}

#[test]
fn printer_fit_comes_from_the_slicer_profile() {
    let d = Dir::new("printer");
    let dirs = slicer(&d);
    // fits, and says how tightly; inheritance supplies the bed of the 0.8 profile
    let o = check_on(&d, &dirs, "ok.reopenscad", "part(\"Plate\") cube([170, 100, 5]);\npart(\"Clip\") translate([0, 0, 20]) cube([20, 10, 5]);\n", &["--printer", "Test Mini 0.8"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(o.answer(), "PASS  2 parts, no checks, fits Test Mini 0.8 nozzle");
    assert_eq!(o.stdout.lines().nth(1), Some("  printer  Test Mini 0.8 nozzle (180.0 × 180.0 × 180.0 mm): 2 parts fit; tightest \"Plate\", 10.0 mm to spare in X"), "{}", o.show());
    // a miss: which dimension, and by how much
    let o = check_on(&d, &dirs, "tall.reopenscad", "part(\"Tower\") cube([20, 20, 190]);\npart(\"Wide\") translate([50, 0, 0]) cube([260, 100, 5]);\n", &["--printer", "Test Mini 0.4 nozzle"]);
    assert_eq!(o.code, 1, "{}", o.show());
    assert_eq!(o.answer(), "FAIL  2 parts, no checks, 2 parts do not fit Test Mini 0.4 nozzle");
    assert_eq!(o.stdout.lines().nth(1), Some("  fail  \"Tower\" does not fit Test Mini 0.4 nozzle: 190.0 mm in Z is 10.0 over 180.0 (180.0 × 180.0 × 180.0 mm)"), "{}", o.show());
    assert!(o.stdout.lines().nth(2).unwrap().starts_with("  fail  \"Wide\" does not fit Test Mini 0.4 nozzle: "), "{}", o.show());
    // print pose counts: the tower fits lying down
    let o = check_on(&d, &dirs, "lying.reopenscad", "part(\"Tower\", print=[90, 0, 0]) cube([20, 20, 175]);\n", &["--printer", "Test Mini 0.4"]);
    assert_eq!(o.code, 0, "{}", o.show());
    // turning about Z is allowed: a 240 mm bar fits a 180 mm bed across the diagonal
    let o = check_on(&d, &dirs, "bar.reopenscad", "part(\"Bar\") cube([240, 8, 5]);\n", &["--printer", "Test Mini 0.4"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.contains("when turned 45.0° about Z"), "{}", o.show());
    let o = check_on(&d, &dirs, "bar2.reopenscad", "part(\"Bar\") cube([256, 8, 5]);\n", &["--printer", "Test Mini 0.4"]);
    assert_eq!(o.code, 1, "{}", o.show());
    // --json carries the profile and every part
    let o = check_on(&d, &dirs, "ok.reopenscad", "part(\"Plate\") cube([170, 100, 5]);\n", &["--printer", "Test Mini 0.8", "--json"]);
    assert!(o.stdout.contains("\"printer\":{\"name\":\"Test Mini 0.8 nozzle\"") && o.stdout.contains("\"area\":[0,0,180,180],\"height\":180") && o.stdout.contains("\"parts\":[{\"name\":\"Plate\",\"fits\":true,\"size\":[170,100,5],\"turn\":0,\"room\":[10,80,175]"), "{}", o.stdout);

    // two nozzles: the slicer accepts what both reach, 300 x 320, not the 350 the bed is drawn with
    let lid = |w: f64, depth: f64| format!("part(\"Lid\") cube([{w}, {depth}, 4]);\n");
    let o = check_on(&d, &dirs, "lid.reopenscad", &lid(320.0, 298.0), &["--printer", "Test Duo"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.contains("(300.0 × 320.0 × 320.0 mm, the area every nozzle reaches): 1 part fits; tightest \"Lid\", 0.0 mm to spare in Y"), "{}", o.show());
    assert!(o.stdout.contains("  note  with wrapping detection on, the slicer also keeps clear of x 145.0 to 256.0, y 310.0 to 326.0"), "{}", o.show());
    let o = check_on(&d, &dirs, "lid.reopenscad", &lid(323.8, 298.0), &["--printer", "Test Duo"]);
    assert_eq!(o.code, 1, "{}", o.show());
    assert!(o.stdout.contains("323.8 mm in Y is 3.8 over 320.0") && o.stdout.contains("it fits the area of one nozzle only"), "{}", o.show());
    let o = check_on(&d, &dirs, "lid.reopenscad", &lid(320.0, 302.0), &["--printer", "Test Duo"]);
    assert!(o.code == 1 && o.stdout.contains("302.0 mm in X is 2.0 over 300.0"), "{}", o.show());

    // an excluded corner: 250 fits beside it, 256 by 256 does not
    let o = check_on(&d, &dirs, "sq.reopenscad", "part(\"P\") cube([256, 228, 2]);\n", &["--printer", "Test Corner"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let o = check_on(&d, &dirs, "sq.reopenscad", "part(\"P\") cube([256, 256, 2]);\n", &["--printer", "Test Corner"]);
    assert_eq!(o.code, 1, "{}", o.show());

    // a PrusaSlicer bundle
    let o = check_on(&d, &dirs, "ini.reopenscad", "part(\"P\") cube([240, 200, 215]);\n", &["--printer", "MK9"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.contains("Ini Printer MK9 (250.0 × 210.0 × 220.0 mm)"), "{}", o.show());

    // pieces are tested one by one; the whole body would not fit
    let body = "part(\"Body\") cube([300, 60, 40]);\nsplit(\"Body\", at=frame([150, 0, 0], [0, 90, 0]), pins=2);\n";
    let o = check_on(&d, &dirs, "long.reopenscad", body, &["--printer", "Test Mini 0.4"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.contains("2 parts fit; tightest \"Body 1\""), "{}", o.show());
    let o = check_on(&d, &dirs, "whole.reopenscad", "part(\"Body\") cube([300, 60, 40]);\n", &["--printer", "Test Mini 0.4"]);
    assert_eq!(o.code, 1, "{}", o.show());
}

#[test]
fn printer_names_and_missing_slicers() {
    let d = Dir::new("printer-names");
    let dirs = slicer(&d);
    let design = "part(\"P\") cube(10);\n";
    // more than one fits the words: the candidates, and no build
    let o = check_on(&d, &dirs, "p.reopenscad", design, &["--printer", "Test"]);
    assert_eq!(o.code, 3, "{}", o.show());
    assert!(o.stdout.is_empty() && o.stderr.contains("\"Test\" fits 5 printer profiles; say which:") && o.stderr.contains("  Test Duo 0.4 nozzle\n") && !o.stderr.contains("fdm_common") && !o.stderr.contains("  Test Mini\n"), "{}", o.show());
    // nothing fits: what there is
    let o = check_on(&d, &dirs, "p.reopenscad", design, &["--printer", "Voron"]);
    assert_eq!(o.code, 3, "{}", o.show());
    assert!(o.stderr.contains("no printer profile is called \"Voron\"") && o.stderr.contains("  Ini Printer MK9\n") && o.stderr.contains("  Test Mini 0.8 nozzle\n"), "{}", o.show());
    // the list: an answer, not an error; each printer with the size an object may have,
    // profiles that differ only in the nozzle on one line, machine models and bases left out
    let o = check_on(&d, &dirs, "p.reopenscad", design, &["--printer", "list"]);
    assert!(o.code == 0 && o.first().contains(" in the installed slicers") && o.first().contains("--printer 256x256x256"), "{}", o.show());
    assert!(!o.stdout.contains("fdm_common") && !o.stdout.contains("  Test Mini  ") && o.stdout.lines().skip(1).all(|l| l.contains(" mm  ")), "{}", o.show());
    let mut names: Vec<&str> = o.stdout.lines().skip(1).map(|l| l.split("  ").find(|w| !w.is_empty()).unwrap()).collect();
    let all = names.len();
    names.dedup();
    assert_eq!(names.len(), all, "no printer twice: {}", o.stdout);
    // it needs no design file
    let listed = run_env(&["check", "--printer", "list"], &[("REOPENSCAD_SLICER_DIRS", &dirs)]);
    assert_eq!((listed.code, &listed.stdout), (0, &o.stdout), "{}", listed.show());
    // a bed given by its size needs no profile, and no slicer
    let o = run_env(&["check", &d.path("p.reopenscad"), "--printer", "200x150x100"], &[("REOPENSCAD_SLICER_DIRS", &d.path("nowhere"))]);
    assert!(o.code == 0 && o.first().contains("fits the given bed") && o.stdout.contains("(200.0 × 150.0 × 100.0 mm): 1 part fits"), "{}", o.show());
    let o = run_env(&["check", &d.path("p.reopenscad"), "--printer", "8x150x100"], &[("REOPENSCAD_SLICER_DIRS", &d.path("nowhere"))]);
    assert!(o.code == 1 && o.stdout.contains("\"P\" does not fit the given bed"), "{}", o.show());
    // a profile that cannot be read is an error, not a guess
    let o = check_on(&d, &dirs, "p.reopenscad", design, &["--printer", "Test Broken"]);
    assert!(o.code == 3 && o.stderr.contains("inherits from \"nothing there\", which was not found"), "{}", o.show());
    // no slicer at all
    let o = check_on(&d, &d.path("no-such-folder"), "p.reopenscad", design, &["--printer", "Test Mini 0.4"]);
    assert_eq!(o.code, 3, "{}", o.show());
    assert!(o.stderr.contains("none was found"), "{}", o.show());
    assert_eq!(check_on(&d, &dirs, "p.reopenscad", design, &["--slice"]).code, 3);
}

#[cfg(unix)]
#[test]
fn slice_asks_the_slicer_and_never_passes_on_silence() {
    use std::os::unix::fs::PermissionsExt;
    let d = Dir::new("printer-slice");
    let dirs = slicer(&d);
    // a stand-in for the slicer: it answers the way Bambu Studio does, through result.json in --outputdir
    let fake = |name: &str, body: &str| {
        let p = d.0.join(name);
        std::fs::write(&p, format!("#!/bin/sh\nout=\nwhile [ $# -gt 0 ]; do if [ \"$1\" = --outputdir ]; then out=$2; fi; last=$1; shift; done\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.to_string_lossy().to_string()
    };
    let design = "part(\"P\") cube(10);\n";
    let f = d.write("p.reopenscad", design);
    let go = |bin: &str, printer: &str| run_env(&["check", &f, "--printer", printer, "--slice"], &[("REOPENSCAD_SLICER_DIRS", dirs.as_str()), ("REOPENSCAD_SLICER_BIN", bin)]);

    let ok = fake("ok.sh", "test -s \"$last\" && echo '{\"return_code\": 0, \"error_string\": \"Success.\"}' > \"$out/result.json\"");
    let o = go(&ok, "Test Mini 0.4");
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.contains("1 part fits; tightest \"P\", 170.0 mm to spare in X, confirmed by slicer"), "{}", o.show());

    let refuse = fake("refuse.sh", "echo '{\"return_code\": -50, \"error_string\": \"One of the plate is empty or has no object fully inside it.\"}' > \"$out/result.json\"");
    let o = go(&refuse, "Test Mini 0.4");
    assert_eq!(o.code, 1, "{}", o.show());
    assert!(o.stdout.contains("  fail  slicer refused \"P\": One of the plate is empty or has no object fully inside it."), "{}", o.show());

    let odd = fake("odd.sh", "echo '{\"return_code\": -102, \"error_string\": \"Found G-code in unprintable area.\"}' > \"$out/result.json\"");
    let o = go(&odd, "Test Mini 0.4");
    assert_eq!(o.code, 1, "an answer that settles nothing is not a pass: {}", o.show());
    assert!(o.stdout.contains("  unknown  \"P\" was not confirmed by slicing: slicer answered -102: Found G-code in unprintable area.") && o.answer().ends_with("1 part not confirmed on Test Mini 0.4 nozzle"), "{}", o.show());

    let silent = fake("silent.sh", "exit 0");
    let o = go(&silent, "Test Mini 0.4");
    assert_eq!(o.code, 1, "{}", o.show());
    assert!(o.stdout.contains("  unknown  \"P\" was not confirmed by slicing: slicer ran but left no result"), "{}", o.show());
    // no process or filament preset names this machine
    let o = go(&ok, "Test Corner");
    assert!(o.code == 1 && o.stdout.contains("no process or filament preset"), "{}", o.show());
    let j = run_env(&["check", &f, "--printer", "Test Mini 0.4", "--slice", "--json"], &[("REOPENSCAD_SLICER_DIRS", dirs.as_str()), ("REOPENSCAD_SLICER_BIN", odd.as_str())]).stdout;
    assert!(j.contains("\"result\":\"fail\",\"exit_code\":1") && j.contains("\"sliced\":{\"result\":\"unknown\",\"detail\":\"slicer answered -102"), "{j}");
}

/// The real thing, where Bambu Studio is installed: the H2D takes 320 mm and not 323.8, 300 mm and not 302.
#[test]
fn the_installed_h2d_profile_matches_what_the_slicer_accepts() {
    if !std::path::Path::new("/Applications/BambuStudio.app/Contents/Resources/profiles/BBL/machine/Bambu Lab H2D 0.8 nozzle.json").is_file() {
        eprintln!("skipped: Bambu Studio is not installed here");
        return;
    }
    let d = Dir::new("printer-h2d");
    for (w, depth, code) in [(319.0, 298.0, 0), (320.0, 300.0, 0), (323.8, 298.0, 1), (319.0, 302.0, 1)] {
        let f = d.write("lid.reopenscad", &format!("part(\"Lid\") cube([{w}, {depth}, 4]);\n"));
        let o = run(&["check", &f, "--printer", "Bambu Lab H2D 0.8 nozzle"]);
        assert_eq!(o.code, code, "{w} x {depth}: {}", o.show());
    }
}
