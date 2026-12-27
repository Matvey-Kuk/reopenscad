//! The standard library: every design under `tests/std/` evaluates, the reference lists
//! exactly the public names, and, when the real binary is there, every design passes
//! `reopenscad check` (its checks prove the claims: gaps, travel, no overlap).
//!
//! The binary is `target/release/reopenscad` (or `$REOPENSCAD_BIN`). It embeds its own copy
//! of std, so it is only used when it is newer than `src/std.reopenscad`; otherwise the
//! binary part is skipped with a note. Build it with `cargo build --release -p reopenscad`.

use reopenscad_lang::*;
use std::path::PathBuf;

fn std_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/std")
}

fn designs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(std_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with(".reopenscad") && !p.to_string_lossy().ends_with(".measure.reopenscad"))
        .collect();
    v.sort();
    v
}

#[test]
fn std_designs_evaluate() {
    let all = designs();
    assert!(all.len() >= 6, "{all:?}");
    for path in all {
        let p = path.to_string_lossy().to_string();
        let scene = match evaluate(&p, &FsLoader, &NoHost, &EvalOptions::default()) {
            Ok(s) => s,
            Err(f) => panic!("{}", f.render_with_source()),
        };
        assert!(!scene.parts.is_empty(), "{p}: no parts");
        assert!(!scene.checks.is_empty(), "{p}: a std test design proves something with check()");
    }
}

#[test]
fn std_reference_lists_the_public_names() {
    let mut public = Vec::new();
    for line in STD_SOURCE.lines() {
        for kw in ["function ", "module ", "component "] {
            if let Some(rest) = line.strip_prefix(kw) {
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                if !name.starts_with('_') {
                    public.push(name);
                }
            }
        }
    }
    assert!(public.len() >= 10, "{public:?}");
    for name in &public {
        assert!(STD_REFERENCE.contains(&format!("{name}(")), "std defines `{name}`, but the reference does not list it");
    }
    let ident = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_alphanumeric() || c == '_');
    for line in STD_REFERENCE.lines() {
        // entry lines are indented by two spaces and read `name(...)` or `x = name(...)`
        if !line.starts_with("  ") || line.starts_with("   ") || !line.contains('(') {
            continue;
        }
        let head = line.trim_start().split('(').next().unwrap();
        let name = match head.split_once(" = ") {
            Some((var, name)) if ident(var) => name,
            _ => head,
        };
        if ident(name) {
            assert!(public.iter().any(|p| p == name), "the reference lists `{name}`, which std does not define");
        }
    }
    assert!(reference_text().contains("gear_pair(m, teeth1, teeth2, h"));
}

#[test]
fn std_errors_help() {
    let run = |src: &str| evaluate_source("t.reopenscad", src, &NoHost, &EvalOptions::default()).map(|_| ()).map_err(|f| f.render());
    let e = run("use <std>\ns = screw(\"M7\");").unwrap_err();
    assert!(e.contains("unknown screw size M7; std knows M2, M2.5, M3, M4, M5, M6 and M8") && e.contains("t.reopenscad:2"), "{e}");
    let e = run("use <std>\ns = screw(3);\ncube(1);\ndifference() { cube(5); s.clearance(5, fit = \"tight\"); }").unwrap_err();
    assert!(e.contains("unknown clearance fit tight") && e.contains("t.reopenscad:4"), "{e}");
    let e = run("use <std>\ng = spur_gear(1, 4, 5);").unwrap_err();
    assert!(e.contains("6 or more"), "{e}");
    let e = run("use <std>\ng = gear_pair(2, 12, 20, 5);").unwrap_err();
    assert!(e.contains("12 and 20 teeth interfere at a pressure angle of 20") && e.contains("pressure_angle = 25"), "{e}");
    run("use <std>\ng = gear_pair(2, 12, 20, 5, pressure_angle = 25);\ncube(1);").unwrap();
    let e = run("use <std>\nknurl(10, 5, pattern = \"zigzag\");").unwrap_err();
    assert!(e.contains("unknown knurl pattern zigzag"), "{e}");
    run("use <std>\ns = screw(2.5);\necho(s.name, s.tap_d);\ncube(1);").unwrap();
}

#[test]
fn std_values() {
    let s = evaluate_source(
        "t.reopenscad",
        "use <std>\ns = screw(\"M3\");\ng = gear_pair(2, 18, 36, 5);\npts = gear_outline(2, 12);\nl = lip([[0, 0], [9, 0], [9, 9], [0, 9]], fit = 0.15);\ncube(1);",
        &NoHost,
        &EvalOptions::default(),
    )
    .unwrap_or_else(|f| panic!("{}", f.render_with_source()));
    let field = |v: &str, f: &str| s.global(v).unwrap().as_record().unwrap().get_str(f).cloned().unwrap();
    assert_eq!(field("s", "d"), Value::Num(3.0));
    assert_eq!(field("s", "tap_d"), Value::Num(2.5));
    assert_eq!(field("s", "normal_d"), Value::Num(3.4));
    assert_eq!(field("g", "distance"), Value::Num(54.0));
    assert_eq!(field("g", "ratio"), Value::Num(2.0));
    assert_eq!(field("l", "gap"), Value::Num(0.15));
    assert_eq!(field("l", "depth"), Value::Num(2.15));
    // the gear profile stays between root and tip circles and has the tooth on +X
    let pts = s.global("pts").unwrap();
    let Value::Mat(m) = &pts else { panic!("{pts:?}") };
    let (mut lo, mut hi) = (f64::MAX, 0.0f64);
    for p in m.iter_rows() {
        let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
        lo = lo.min(r);
        hi = hi.max(r);
    }
    assert!((hi - 14.0).abs() < 1e-9, "tip radius {hi}");
    assert!((lo - 9.5).abs() < 1e-9, "root radius {lo}");
    // counter-clockwise, no repeated points
    let area: f64 = (0..m.rows()).map(|i| { let a = m.row(i); let b = m.row((i + 1) % m.rows()); a[0] * b[1] - b[0] * a[1] }).sum::<f64>() / 2.0;
    assert!(area > 0.0 && area < std::f64::consts::PI * 14.0 * 14.0 && area > std::f64::consts::PI * 9.5 * 9.5);
    for i in 0..m.rows() {
        let a = m.row(i);
        let b = m.row((i + 1) % m.rows());
        assert!((a[0] - b[0]).abs() + (a[1] - b[1]).abs() > 1e-9, "point {i} repeats");
    }
}

fn binary() -> Option<PathBuf> {
    let bin = match std::env::var("REOPENSCAD_BIN") {
        Ok(p) => PathBuf::from(p),
        Err(_) => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/release/reopenscad"),
    };
    let built = std::fs::metadata(&bin).ok()?.modified().ok()?;
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/std.reopenscad");
    let edited = std::fs::metadata(src).ok()?.modified().ok()?;
    if built < edited && std::env::var("REOPENSCAD_BIN").is_err() {
        eprintln!("skipped: {} is older than std.reopenscad; rebuild it with `cargo build --release -p reopenscad`", bin.display());
        return None;
    }
    Some(bin)
}

#[test]
fn std_designs_pass_check_in_the_real_binary() {
    let Some(bin) = binary() else {
        eprintln!("skipped: no current target/release/reopenscad");
        return;
    };
    let mut failed = Vec::new();
    for path in designs() {
        let out = std::process::Command::new(&bin).arg("check").arg(&path).env("XDG_CACHE_HOME", std::env::temp_dir().join("reopenscad-test-no-viewer")).output().expect("the binary runs");
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        println!("{}\n{text}", path.display());
        if !out.status.success() {
            failed.push(format!("{}:\n{text}", path.display()));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn every_std_name_has_help_and_a_signature() {
    let names = std_names();
    assert!(names.len() >= 30, "{names:?}");
    for want in ["fit_gap", "hole", "screw", "screw.bolt", "screw.clearance_d", "lip.groove", "hinge", "hinge.leaf_a", "hinge.pin", "gear_pair.second", "honeycomb_panel"] {
        assert!(names.contains(&want), "std_names() lacks `{want}`: {names:?}");
    }
    for n in &names {
        let h = help(n).unwrap_or_else(|| panic!("no help for std `{n}`"));
        assert!(h.starts_with("std ") || h.contains(" of std "), "{n}: the first line says it belongs to std: {h}");
        let sig = signature(n).unwrap_or_else(|| panic!("no signature for std `{n}`"));
        assert!(sig.contains('(') && sig.ends_with(')'), "{sig}");
        // screw() is also a statement of loads(), where the library is not in the way
        let statement = setup_statement(n).is_some();
        assert!((builtin(n).is_none() || statement) && host_fn(n).is_none(), "`{n}` is also built in");
    }
    // nothing documented that does not exist
    for (n, _) in STD_HELP {
        assert!(names.contains(n), "help for `{n}`, which std does not define");
    }
    // signatures are read from the source
    assert_eq!(signature("screw").unwrap(), "screw(size)");
    assert_eq!(signature("hole").unwrap(), "hole(d, h, fit=\"normal\")");
    assert_eq!(signature("screw.bolt").unwrap(), "screw(size).bolt(length, head=\"socket\", threaded=false, fit=, lift=0)");
    assert_eq!(signature("screw.threaded").unwrap(), "screw(size).threaded(h, fit=)");
    assert_eq!(signature("screw.insert").unwrap(), "screw(size).insert(depth=insert_l + 1)");
    assert_eq!(signature("hinge").unwrap(), "hinge(width, d=6, knuckles=5, fit=0.3, leaf=12, t=2, captive=true, pin_size=0, grip=0.05)");
    assert_eq!(signature("hinge.pin").unwrap(), "hinge(width, ...).pin()");
    assert_eq!(signature("gear_pair.first").unwrap(), "gear_pair(m, teeth1, teeth2, h, ...).first(turn=0)");
    // a member name alone works when only one component has it
    assert_eq!(signature("bolt"), signature("screw.bolt"));
    assert_eq!(help("bolt"), help("screw.bolt"));
    assert_eq!(help("tongue"), help("lip.tongue"));
    assert_eq!(std_kind("screw"), Some("component"));
    assert_eq!(std_kind("knurl"), Some("module"));
    assert_eq!(std_kind("clearance_d"), Some("function"));
    assert!(help("no_such_thing").is_none() && signature("screw.no_such").is_none());
    // built-in names keep their own help
    assert!(help("cube").unwrap().starts_with("Box from the origin"));
    // the bolt says where its origin is and how it pairs with a threaded hole
    let b = help("screw.bolt").unwrap();
    assert!(b.contains("head occupies z = 0..head_h") && b.contains("threaded=true") && b.contains("smooth shank overlaps"), "{b}");
    let s = help("screw").unwrap();
    assert!(s.contains("cuts down into -Z") && s.contains("z = 0..head_h"), "{s}");
}

#[test]
fn std_overview_fits_one_screen() {
    let o = help("std").unwrap();
    assert_eq!(signature("std").unwrap(), "use <std>");
    assert!(o.lines().count() <= 40, "{} lines", o.lines().count());
    // every top-level signature is shown as the source has it
    for n in std_names().iter().filter(|n| !n.contains('.')) {
        let sig = signature(n).unwrap();
        assert!(o.contains(&sig), "the overview does not show `{sig}`");
    }
    // and every member is named
    for n in std_names().iter().filter(|n| n.contains('.')) {
        let member = n.split_once('.').unwrap().1;
        assert!(o.contains(&format!("{member}(")), "the overview does not name `{n}`");
    }
    assert!(reference_text().contains(o));
}

#[test]
fn component_help_names_every_field_and_member() {
    for owner in std_names().iter().filter(|n| std_kind(n) == Some("component") && !n.contains('.')) {
        let h = help(owner).unwrap();
        for n in std_names().iter().filter(|n| n.starts_with(&format!("{owner}."))) {
            let member = n.split_once('.').unwrap().1;
            assert!(h.contains(&format!("{member}(")), "help for `{owner}` does not mention `{member}()`");
        }
    }
    // fields that the help promises exist
    let s = evaluate_source("t.reopenscad", "use <std>\ns = screw(3);\nh = hinge(40);\nl = lip([[0, 0], [9, 0], [9, 9], [0, 9]]);\ncube(1);", &NoHost, &EvalOptions::default())
        .unwrap_or_else(|f| panic!("{}", f.render_with_source()));
    let has = |v: &str, fields: &[&str]| {
        let g = s.global(v).unwrap();
        let r = g.as_record().unwrap();
        for f in fields {
            assert!(r.get_str(f).is_some(), "`{v}` has no field `{f}`");
        }
    };
    has("s", &["d", "pitch", "close_d", "normal_d", "loose_d", "tap_d", "insert_d", "insert_l", "head_d", "head_h", "csk_d", "nut_flats", "nut_h", "name"]);
    has("h", &["axis", "pin_d", "gap", "segment", "reach", "span", "leaf_a", "leaf_b", "knuckles_a", "knuckles_b", "pin"]);
    has("l", &["h", "w", "inset", "gap", "depth"]);
    assert_eq!(s.global("s").unwrap().repr(), "screw(3) {name: \"M3\", d: 3, pitch: 0.5, ... +11 fields, 1 function, 9 modules}");
}

#[test]
fn std_help_examples_are_three_lines_that_evaluate() {
    let mut seen = 0;
    for (name, h) in STD_HELP {
        let Some((_, example)) = h.split_once("  Example (after `use <std>`):\n") else {
            assert!(name.contains('.'), "`{name}` has no example");
            continue;
        };
        seen += 1;
        let lines: Vec<&str> = example.lines().collect();
        assert_eq!(lines.len(), 3, "`{name}`: the example has {} lines", lines.len());
        let src = format!("use <std>\n{}\n", lines.iter().map(|l| l.trim()).collect::<Vec<_>>().join("\n"));
        let scene = evaluate_source("example.reopenscad", &src, &NoHost, &EvalOptions::default()).unwrap_or_else(|f| panic!("example of `{name}`:\n{}", f.render_with_source()));
        assert!(!scene.parts.is_empty(), "`{name}`: the example builds nothing");
    }
    assert!(seen >= 12, "{seen}");
}

#[test]
fn hinge_dimensions_and_errors() {
    let run = |src: &str| evaluate_source("t.reopenscad", src, &NoHost, &EvalOptions::default()).map_err(|f| f.render());
    let s = run("use <std>\nh = hinge(40);\nf = hinge(30, d = 5, pin_size = 1.75, captive = false, fit = \"close\", knuckles = 3, t = 2);\npart(\"A\") h.leaf_a();\npart(\"B\") h.leaf_b();\npart(\"P\") f.pin();").unwrap();
    let field = |v: &str, f: &str| s.global(v).unwrap().as_record().unwrap().get_str(f).cloned().unwrap();
    assert_eq!(field("h", "pin_d"), Value::Num(3.0));
    assert_eq!(field("h", "gap"), Value::Num(0.3));
    assert_eq!(field("h", "segment"), Value::Num((40.0 - 4.0 * 0.3) / 5.0));
    assert_eq!(field("h", "span"), Value::Num(2.0 * (3.0 + 0.3 + 12.0)));
    assert_eq!(field("f", "pin_d"), Value::Num(1.75));
    assert_eq!(field("f", "gap"), Value::Num(0.1));
    // the axis runs along +X through the middle of the barrel
    let axis = field("h", "axis");
    let a = axis.as_frame().unwrap();
    assert!(a.origin == [0.0, 0.0, 3.0] && (a.z[0] - 1.0).abs() < 1e-12 && a.z[1].abs() < 1e-12 && a.z[2].abs() < 1e-12, "{a:?}");
    let e = run("use <std>\nh = hinge(40, knuckles = 4);").unwrap_err();
    assert!(e.contains("`knuckles` must be an odd number of 3 or more, got 4"), "{e}");
    let e = run("use <std>\nh = hinge(40, d = 3);").unwrap_err();
    assert!(e.contains("at least twice the leaf thickness"), "{e}");
    let e = run("use <std>\nh = hinge(40, pin_size = 5);").unwrap_err();
    assert!(e.contains("leaves a wall of 0.2"), "{e}");
    let e = run("use <std>\nh = hinge(8, knuckles = 7);").unwrap_err();
    assert!(e.contains("keep 2 or more"), "{e}");
    let e = run("use <std>\nh = hinge(40, fit = 0);").unwrap_err();
    assert!(e.contains("print as one piece"), "{e}");
}
