//! Scans end to end: `scan`, `compare`, the scan functions in a design and in a measurement
//! file. The scans are small meshes written into a temporary directory.

mod common;
use common::*;

/// A binary STL of triangles given by their corners.
fn stl(tris: &[[[f64; 3]; 3]]) -> Vec<u8> {
    let mut b = vec![0u8; 80];
    b.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for t in tris {
        b.extend_from_slice(&[0u8; 12]);
        for v in t {
            for x in v {
                b.extend_from_slice(&(*x as f32).to_le_bytes());
            }
        }
        b.extend_from_slice(&[0u8; 2]);
    }
    b
}

/// The faces of a box, outward, each split into `n` x `n` squares; `open_top` leaves the top out.
fn box_tris(lo: [f64; 3], hi: [f64; 3], n: usize, flip: bool, open_top: bool, out: &mut Vec<[[f64; 3]; 3]>) {
    for axis in 0..3 {
        for side in 0..2 {
            if open_top && axis == 2 && side == 1 {
                continue;
            }
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for i in 0..n {
                for j in 0..n {
                    let at = |a: usize, b: usize| {
                        let mut p = [0.0; 3];
                        p[axis] = if side == 1 { hi[axis] } else { lo[axis] };
                        p[u] = lo[u] + (hi[u] - lo[u]) * a as f64 / n as f64;
                        p[v] = lo[v] + (hi[v] - lo[v]) * b as f64 / n as f64;
                        p
                    };
                    let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                    // counter-clockwise seen from outside
                    let quads = if (side == 1) != flip { [[a, b, c], [a, c, d]] } else { [[a, c, b], [a, d, c]] };
                    out.extend_from_slice(&quads);
                }
            }
        }
    }
}

/// A tray 60 x 40 x 20 with 2 mm walls and floor, open at the top, as a scanner would see it:
/// outside and inside surfaces joined at the rim.
fn tray() -> Vec<u8> {
    let mut t = Vec::new();
    box_tris([-30.0, -20.0, 0.0], [30.0, 20.0, 20.0], 8, false, true, &mut t);
    box_tris([-28.0, -18.0, 2.0], [28.0, 18.0, 20.0], 8, true, true, &mut t);
    // the rim: four strips at z = 20 between the outer and the inner wall
    let (o, i) = ([[-30.0, -20.0], [30.0, -20.0], [30.0, 20.0], [-30.0, 20.0]], [[-28.0, -18.0], [28.0, -18.0], [28.0, 18.0], [-28.0, 18.0]]);
    for k in 0..4 {
        for s in 0..8 {
            let at = |c: &[[f64; 2]; 4], s: usize| {
                let (p, q) = (c[k], c[(k + 1) % 4]);
                [p[0] + (q[0] - p[0]) * s as f64 / 8.0, p[1] + (q[1] - p[1]) * s as f64 / 8.0, 20.0]
            };
            let (a, b, c, d) = (at(&o, s), at(&o, s + 1), at(&i, s + 1), at(&i, s));
            t.push([a, b, c]);
            t.push([a, c, d]);
        }
    }
    stl(&t)
}

/// A closed block with its corner at the origin: 10 x 20 x 30.
fn block() -> Vec<u8> {
    let mut t = Vec::new();
    box_tris([0.0, 0.0, 0.0], [10.0, 20.0, 30.0], 2, false, false, &mut t);
    stl(&t)
}

fn write_bytes(d: &Dir, name: &str, bytes: &[u8]) -> String {
    let p = d.0.join(name);
    std::fs::write(&p, bytes).unwrap();
    p.to_string_lossy().to_string()
}

#[test]
fn scan_reports_the_file_and_keeps_a_cleaned_copy() {
    let d = Dir::new("scan");
    let f = write_bytes(&d, "tray.stl", &tray());
    let o = run(&["scan", &f]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.first().starts_with("tray.stl: 60.0 x 40.0 x 20.0 mm, "), "{}", o.show());
    assert!(o.stdout.contains("1 piece, closed"), "{}", o.show());
    assert!(o.stdout.contains("  pose      rotate=[0, 0, 0], move=[0, 0, 0]"), "{}", o.show());
    assert!(o.stdout.contains("ask: Is the more open side of the part up?"), "{}", o.show());
    assert!(o.stdout.contains("plane_1 = frame("), "{}", o.show());
    assert!(o.stdout.contains("show(scan(\"tray.stl\", rotate=[0, 0, 0], move=[0, 0, 0]));"), "{}", o.show());
    assert!(o.stdout.contains("cleaned copy kept in .cache/scans"), "{}", o.show());
    let cached: Vec<_> = std::fs::read_dir(d.0.join(".cache/scans")).unwrap().flatten().collect();
    assert_eq!(cached.len(), 1, "one cleaned copy");

    // the second run reads the copy and says the same
    let again = run(&["scan", &f]);
    assert!(again.stdout.contains("cleaned copy read from .cache/scans"), "{}", again.show());
    let body = |s: &str| s.lines().filter(|l| !l.contains(".cache/scans")).collect::<Vec<_>>().join("\n");
    assert_eq!(body(&o.stdout), body(&again.stdout));

    // --no-cache writes nothing
    let d2 = Dir::new("scan-nocache");
    let f2 = write_bytes(&d2, "tray.stl", &tray());
    let o = run(&["scan", &f2, "--no-cache"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(!d2.exists(".cache"));

    // JSON
    let j = run(&["scan", &f, "--json"]);
    assert_eq!(j.code, 0, "{}", j.show());
    assert_eq!(json_num(&j.stdout, "triangles"), Some((5 * 128 + 5 * 128 + 64) as f64));
    assert_eq!(json_str(&j.stdout, "confidence").as_deref(), Some("high"));
    assert!(j.stdout.contains("\"code\":\"scan(\\\"tray.stl\\\", rotate=[0, 0, 0], move=[0, 0, 0])\""), "{}", j.show());
}

#[test]
fn scan_levels_on_picked_points() {
    let d = Dir::new("scan-level");
    let f = write_bytes(&d, "block.stl", &block());
    // three points on the face x = 10: that face goes down
    let o = run(&["scan", &f, "--level", "[[10,0,0],[10,20,0],[10,0,30],[10,20,30]]", "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.contains("\"picked\":true"), "{}", o.show());
    assert!(o.stdout.contains("\"rotate\":[0,90,0]") || o.stdout.contains("\"rotate\":[0,90,-0]"), "{}", o.show());

    let bad = run(&["scan", &f, "--level", "[[1,2,3]]"]);
    assert_eq!(bad.code, 3, "{}", bad.show());
    let missing = run(&["scan", &d.path("nope.stl")]);
    assert_eq!(missing.code, 3, "{}", missing.show());
    let junk = write_bytes(&d, "junk.stl", b"not a mesh at all");
    let o = run(&["scan", &junk]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.first().starts_with("ERROR"), "{}", o.show());
}

/// The pose of `scan(file, rotate=, move=)` is: turn about the origin, X first, then Y, then
/// Z, and then move. A block with its corner at the origin tells every other order apart.
#[test]
fn a_scan_is_turned_about_the_origin_x_then_y_then_z_and_then_moved() {
    let d = Dir::new("scan-pose");
    write_bytes(&d, "block.stl", &block());
    let f = d.write(
        "pose.reopenscad",
        r#"a = scan("block.stl", rotate=[90, 0, 90], move=[1, 2, 3]);
b = scan("block.stl", rotate=[90, 90, 0]);
c = scan("block.stl", rotate=[30, 45, 60], move=[1, 2, 3]);
part("A", ref=true) show(a);
part("B", ref=true) show(b);
part("C", ref=true) show(c);
// the same turns written as nested transforms of a solid: the innermost is applied first
part("Solid", ref=true) translate([1, 2, 3]) rotate([0, 0, 60]) rotate([0, 45, 0]) rotate([30, 0, 0]) cube([10, 20, 30]);
"#,
    );
    // x: [0,10] y: [0,20] z: [0,30]. About X by 90: y -> z, z -> -y. About Z by 90: x -> y, y -> -x.
    let o = run(&["measure", &f, "bounds(\"A\")", "bounds(\"B\")"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.contains("bounds(\"A\") = [[1, 2, 3], [31, 12, 23]]"), "{}", o.show());
    // X by 90 gives x [0,10], y [-30,0], z [0,20]; then Y by 90 (z -> x, x -> -z): x [0,20], y [-30,0], z [-10,0]
    assert!(o.stdout.contains("bounds(\"B\") = [[0, -30, -10], [20, 0, 0]]"), "{}", o.show());

    // the scan and the solid posed the same way coincide
    let o = run(&["compare", &format!("{f}#C"), &format!("{f}#Solid"), "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let worst = json_num(&o.stdout, "deviation").unwrap().abs().max(json_num(&o.stdout, "rms").unwrap());
    assert!(worst < 1e-4, "{}", o.show());
    let o = run(&["measure", &f, "bounds(\"C\")[0][0] - bounds(\"Solid\")[0][0]", "bounds(\"C\")[1][2] - bounds(\"Solid\")[1][2]"]);
    for l in o.stdout.lines().filter(|l| l.contains(" = ")) {
        let v: f64 = l.rsplit(" = ").next().unwrap().trim().parse().unwrap();
        assert!(v.abs() < 1e-4, "{}", o.show());
    }
    // a ray lands where the posed corner is: the corner [10, 20, 30] of A is at [31, 12, 23]
    let o = run(&["measure", &f, "ray(a, from=[30.5, 11.5, 50], dir=[0, 0, -1])[0].z", "len(ray(a, from=[31.5, 11.5, 50], dir=[0, 0, -1]))"]);
    assert!(o.stdout.contains("[0].z = 23\n") && o.stdout.contains(")) = 0\n"), "{}", o.show());
}

const TRAY_DESIGN: &str = r#"raw = scan("tray.stl", rotate=[0, 0, 90], move=[5, 0, 1]);
part("Scan", ref=true) show(raw);
body = fit_rrect(raw, z=11);
inside = fit_rrect(raw, z=11, side="inner");
floor = fit_plane(raw, in=[[-10, -10, 2.5], [10, 10, 3.5]]);
wall = (body.size[0] - inside.size[0]) / 2;
part("Model") translate(concat(body.centre, [1])) difference() {
  translate([-body.size[0] / 2, -body.size[1] / 2, 0]) cube([body.size[0], body.size[1], 20.5]);
  translate([-inside.size[0] / 2, -inside.size[1] / 2, floor.offset - 1]) cube([inside.size[0], inside.size[1], 30]);
}
check(abs(wall - 2) < 0.01, "wall is 2 mm");
check(deviation("Model", raw) < 0.1, "model follows the scan");
check(deviation("Model", raw, p=100) < 0.1, "nowhere off by more than 0.1");
check(fit_circle(raw, z=11).d > 0, "a circle in a box");
"#;

#[test]
fn a_design_is_built_from_measurements_of_a_scan() {
    let d = Dir::new("scan-design");
    write_bytes(&d, "tray.stl", &tray());
    let f = d.write("tray.reopenscad", TRAY_DESIGN);
    let o = run(&["check", &f]);
    // the rim of the model is 0.5 mm higher than the scan's: p=100 sees it, p=95 does not.
    // The circle cannot be fitted: unknown, never a pass.
    assert_eq!(o.code, 1, "{}", o.show());
    assert_eq!(o.answer(), "FAIL  2 parts, 2 of 4 checks passed", "{}", o.show());
    assert!(o.stdout.contains("  fail  nowhere off by more than 0.1: deviation 0.5 >= 0.1"), "{}", o.show());
    assert!(o.stdout.contains("  unknown  a circle in a box: fit_circle of scan \"tray.stl\": the points scatter by"), "{}", o.show());
    // the scan part is shown, not a solid: no collision with the model that lies on it
    assert!(!o.stdout.contains("overlap"), "{}", o.show());

    // measured values: the scan was turned by 90 degrees, so 40 is along X
    let o = run(&["measure", &f, "body.size", "body.r", "inside.size", "floor.offset", "body.coverage", "fit_rrect(\"Model\", z=11).size", "fit_plane(\"Scan\", in=[[-10, -10, 2.5], [10, 10, 3.5]]).offset"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert_eq!(lines[0], "body.size = [40, 60]", "{}", o.show());
    assert_eq!(lines[1], "body.r = 0");
    assert_eq!(lines[2], "inside.size = [36, 56]");
    assert_eq!(lines[3], "floor.offset = 3");
    assert_eq!(lines[4], "body.coverage = 1");
    assert_eq!(lines[5], "fit_rrect(\"Model\", z=11).size = [40, 60]");
    assert_eq!(lines[6], "fit_plane(\"Scan\", in=[[-10, -10, 2.5], [10, 10, 3.5]]).offset = 3");

    // a value the geometry needs that cannot be measured stops the build with the reason
    let bad = d.write("bad.reopenscad", "raw = scan(\"tray.stl\");\nc = fit_circle(raw, z=11);\npart(\"P\") cylinder(d=c.d, h=5);\n");
    let o = run(&["check", &bad]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("fit_circle of scan \"tray.stl\": the points scatter by"), "{}", o.show());
    // a part name is measured only where finished parts exist
    let early = d.write("early.reopenscad", "part(\"P\") cube(10);\nw = fit_rrect(\"P\", z=5);\n");
    let o = run(&["check", &early]);
    assert_eq!(o.code, 2, "{}", o.show());
    // a missing scan file
    let none = d.write("none.reopenscad", "raw = scan(\"missing.stl\");\npart(\"S\", ref=true) show(raw);\n");
    let o = run(&["check", &none]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("missing.stl"), "{}", o.show());
    // a scan is never a solid
    let cut = d.write("cut.reopenscad", "raw = scan(\"tray.stl\");\npart(\"P\") difference() { cube(100, center=true); show(raw); }\n");
    let o = run(&["check", &cut]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("a scan is never a solid"), "{}", o.show());
}

#[test]
fn a_measurement_file_reads_the_scan_and_the_model() {
    let d = Dir::new("scan-measure");
    write_bytes(&d, "tray.stl", &tray());
    let f = d.write("tray.reopenscad", TRAY_DESIGN);
    d.write(
        "tray.measure.reopenscad",
        r#"row("outer", scan=fit_rrect(raw, z=11).size, model=fit_rrect("Model", z=11).size);
row("inner x", scan=fit_rrect(raw, z=11, side="inner").size[0], model=fit_rrect("Model", z=11, side="inner").size[0]);
row("floor", scan=fit_plane(raw, in=[[-10, -10, 2.5], [10, 10, 3.5]]).offset, model=fit_plane("Model", in=[[-10, -10, 2.5], [10, 10, 3.5]]).offset);
row("rim", scan=ray(raw, from=[24, 0, 50], dir=[0, 0, -1])[0].z, model=ray("Model", from=[24, 0, 50], dir=[0, 0, -1])[0].z);
row("wall line", scan=fit_line(raw, z=11, in=[[-10, 29.5], [20, 31]]).point[1], model=fit_line("Model", z=11, in=[[-10, 29.5], [20, 31]]).point[1]);
row("cells", scan=len(heights(raw, step=10)), model=len(heights("Model", step=10)[0]));
row("circle", scan=fit_circle(raw, z=11).d, model=len(section("Model", z=11)));
"#,
    );
    let o = run(&["measure", &f]);
    // one cell is unknown: exit 1
    assert_eq!(o.code, 1, "{}", o.show());
    let row = |name: &str| -> Vec<String> { o.stdout.lines().find(|l| l.starts_with(name)).unwrap_or_else(|| panic!("no row {name}\n{}", o.show()))[name.len()..].split("  ").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect() };
    assert_eq!(row("outer"), ["[40, 60]", "[40, 60]", "-"], "{}", o.show());
    assert_eq!(row("inner x")[..2], ["36", "36"], "{}", o.show());
    assert_eq!(row("floor")[..2], ["3", "3"], "{}", o.show());
    assert_eq!(row("rim"), ["21", "21.5", "+0.5"], "{}", o.show());
    assert_eq!(row("wall line")[..2], ["30", "30"], "{}", o.show());
    assert_eq!(row("cells")[..2], ["6", "4"], "{}", o.show());
    assert_eq!(row("circle")[..2], ["unknown", "2"], "{}", o.show());
    // the reason once, then the cells it explains
    let at = o.stdout.lines().position(|l| l.starts_with("  unknown  fit_circle of scan \"tray.stl\"")).unwrap_or_else(|| panic!("{}", o.show()));
    assert_eq!(o.stdout.lines().nth(at + 1), Some("           in circle (scan)"), "{}", o.show());
    assert_eq!(o.stdout.matches("fit_circle of scan").count(), 1, "{}", o.show());
}

#[test]
fn compare_gives_signed_deviation_worst_first() {
    let d = Dir::new("compare");
    let scan = write_bytes(&d, "tray.stl", &tray());
    // 1 mm taller than the scan, and 1 mm narrower at +x
    let f = d.write(
        "model.reopenscad",
        r#"part("Tray") difference() {
  translate([-30, -20, 0]) cube([59, 40, 21]);
  translate([-28, -18, 2]) cube([55, 36, 20]);
}
part("Jig", ref=true) translate([100, 0, 0]) cube(5);
"#,
    );
    let o = run(&["compare", &f, &scan]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.first().starts_with("model.reopenscad vs tray.stl: p95 deviation "), "{}", o.show());
    // the worst place is the inner edge of the taller rim: 1 mm up and 1 mm in from the scan's
    assert!(o.first().contains("worst +1.41 mm at [27.0, "), "{}", o.show());
    assert!(o.stdout.contains("  sign   positive: model.reopenscad is outside tray.stl; negative: inside"), "{}", o.show());
    // the taller rim is outside the scan (+), the outer wall moved inwards is inside it (-1)
    let places: Vec<&str> = o.stdout.lines().filter(|l| l.contains(" mm at [") && l.contains("mm2 spanning")).collect();
    assert!(places[0].trim_start().starts_with("+1.414 mm at [27.0, ") && places[0].contains(", 21.0]"), "{}", o.show());
    assert!(places.iter().any(|l| l.trim_start().starts_with("-1 mm at [29.0, ")), "{}", o.show());

    // the other way round every sign flips; a part can be named
    let r = run(&["compare", &scan, &format!("{f}#Tray"), "--json"]);
    assert_eq!(r.code, 0, "{}", r.show());
    assert_eq!(json_str(&r.stdout, "sign").as_deref(), Some("positive: tray.stl is outside model.reopenscad#Tray; negative: inside"));
    let j = &r.stdout;
    let (min, max) = (json_num(&j[j.find("\"min\":").unwrap()..], "deviation").unwrap(), json_num(&j[j.find("\"max\":").unwrap()..], "deviation").unwrap());
    assert!((min + 1.0).abs() < 1e-3 && (max - 1.0).abs() < 1e-3, "{min} {max}\n{}", r.show());

    // inside a box that leaves the +x wall and the rim out, the two agree
    let b = run(&["compare", &scan, &f, "--in", "[[-40, -30, -1], [20, 30, 15]]", "--p", "100", "--json"]);
    assert_eq!(b.code, 0, "{}", b.show());
    assert!(json_num(&b.stdout, "deviation").unwrap() < 1e-4, "{}", b.show());
    assert_eq!(json_num(&b.stdout[b.stdout.find("\"uncovered\":").unwrap()..], "area"), Some(0.0), "{}", b.show());

    // half a scan: the model's other half is reported as not covered
    let mut half = Vec::new();
    box_tris([-30.0, -20.0, 0.0], [0.0, 20.0, 20.0], 8, false, true, &mut half);
    let half = write_bytes(&d, "half.stl", &stl(&half));
    let u = run(&["compare", &f, &half]);
    assert_eq!(u.code, 0, "{}", u.show());
    assert!(u.stdout.contains("surface of model.reopenscad not covered by half.stl"), "{}", u.show());

    // usage
    assert_eq!(run(&["compare", &f]).code, 3);
    assert_eq!(run(&["compare", &f, &d.path("nope.stl")]).code, 3);
    assert_eq!(run(&["compare", &format!("{f}#Nope"), &scan]).code, 3);
    assert_eq!(run(&["compare", &f, &scan, "--in", "[1,2]"]).code, 3);
    assert_eq!(run(&["compare", &f, &scan, "--p", "120"]).code, 3);
}
