//! `render`: the real binary writes PNGs that decode, show what was asked, and say where
//! every millimetre landed.

mod common;
use common::*;
use reopenscad::json::Json;

struct Png {
    w: u32,
    h: u32,
    /// RGBA, row by row.
    rgb: Vec<u8>,
}

impl Png {
    fn read(path: &str) -> Png {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let (w, h, rgb) = reopenscad_render::decode_png(&bytes).unwrap_or_else(|e| panic!("{path} does not decode: {e}"));
        assert_eq!(rgb.len(), (w * h * 4) as usize);
        Png { w, h, rgb }
    }
    fn at(&self, x: i64, y: i64) -> [u8; 3] {
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }
    /// Paper and its light grid are near white; a part is coloured or dark.
    fn is_ink(&self, x: i64, y: i64) -> bool {
        let c = self.at(x, y);
        let (lo, hi) = (*c.iter().min().unwrap() as i32, *c.iter().max().unwrap() as i32);
        hi - lo > 60 || hi < 100
    }
}

fn json(o: &Out) -> Json {
    Json::parse(o.stdout.trim()).unwrap_or_else(|e| panic!("not JSON ({e}): {}", o.show()))
}

fn v3(j: &Json, key: &str) -> [f64; 3] {
    j.get(key).and_then(|v| v.as_vec3()).unwrap_or_else(|| panic!("no {key}"))
}

/// Pixel of a point in mm, by the rule the JSON states.
fn pixel(panel: &Json, p: [f64; 3]) -> [f64; 2] {
    let c = panel.get("camera").unwrap();
    let (center, right, up) = (v3(c, "center"), v3(c, "right"), v3(c, "up"));
    let k = c.get("px_per_mm").unwrap().as_f64().unwrap();
    let o = c.get("center_px").unwrap().as_arr().unwrap();
    let d = [p[0] - center[0], p[1] - center[1], p[2] - center[2]];
    let dot = |a: [f64; 3]| a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
    [o[0].as_f64().unwrap() + k * dot(right), o[1].as_f64().unwrap() - k * dot(up)]
}

/// The inside of a panel's plot, clear of its border and ticks: x range and y range.
fn inside(panel: &Json) -> (std::ops::Range<i64>, std::ops::Range<i64>) {
    let r = panel.get("rect").unwrap();
    let n = |k: &str| r.get(k).unwrap().as_f64().unwrap() as i64;
    (n("x") + 3..n("x") + n("w") - 3, n("y") + 3..n("y") + n("h") - 3)
}

fn panels(j: &Json) -> &[Json] {
    j.get("panels").and_then(|p| p.as_arr()).expect("panels")
}

#[test]
fn default_sheet_is_written_next_to_the_design() {
    let d = Dir::new("render-sheet");
    let f = d.write("case.reopenscad", EXAMPLE);
    let o = run(&["render", &f]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.first().starts_with("WROTE  ") && o.first().contains("case.png, 1600x1200, sheet of top, isometric, front and right views of 2 parts"), "{}", o.show());
    let png = Png::read(&d.path("case.png"));
    assert_eq!((png.w, png.h), (1600, 1200));

    let out = d.path("small.png");
    let o = run(&["render", &f, "--size", "640x480", "-o", &out, "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let j = json(&o);
    assert_eq!(j.get("path").and_then(|p| p.as_str()), Some(out.as_str()));
    assert_eq!((j.get("width").unwrap().as_f64(), j.get("height").unwrap().as_f64()), (Some(640.0), Some(480.0)));
    assert_eq!(panels(&j).len(), 4, "{}", o.show());
    let b = j.get("bounds").unwrap();
    assert_eq!((v3(b, "min"), v3(b, "max")), ([0.0, 0.0, 0.0], [80.0, 50.0, 32.0]));
    let png = Png::read(&out);
    assert_eq!((png.w, png.h), (640, 480));
}

#[test]
fn top_view_has_the_extents_the_camera_reports() {
    let d = Dir::new("render-top");
    let f = d.write("case.reopenscad", EXAMPLE);
    let out = d.path("top.png");
    let o = run(&["render", &f, "--view", "top", "--size", "800x600", "-o", &out, "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let j = json(&o);
    let panel = &panels(&j)[0];
    assert_eq!(panel.get("kind").and_then(|k| k.as_str()), Some("view"));
    let png = Png::read(&out);
    // the 80 x 50 mm outline, seen from +Z with +Y up
    let (a, b) = (pixel(panel, [0.0, 0.0, 0.0]), pixel(panel, [80.0, 50.0, 0.0]));
    assert!(a[0] < b[0] && a[1] > b[1], "x grows right and y grows up: {a:?} {b:?}");
    let row = ((a[1] + b[1]) / 2.0).round() as i64;
    let col = ((a[0] + b[0]) / 2.0).round() as i64;
    let (px, py) = inside(panel);
    let xs: Vec<i64> = px.filter(|&x| png.is_ink(x, row)).collect();
    let ys: Vec<i64> = py.filter(|&y| png.is_ink(col, y)).collect();
    let near = |got: i64, want: f64| (got as f64 - want).abs() <= 2.0;
    assert!(near(xs[0], a[0]) && near(*xs.last().unwrap(), b[0]), "x extent {}..{} but the camera says {}..{}", xs[0], xs.last().unwrap(), a[0], b[0]);
    assert!(near(ys[0], b[1]) && near(*ys.last().unwrap(), a[1]), "y extent {}..{} but the camera says {}..{}", ys[0], ys.last().unwrap(), b[1], a[1]);
    // and the scale is what it says: 80 mm span this many pixels
    let k = panel.get("camera").unwrap().get("px_per_mm").unwrap().as_f64().unwrap();
    assert!(((b[0] - a[0]) - 80.0 * k).abs() < 1e-6);
}

#[test]
fn at_centres_on_the_failing_check() {
    let d = Dir::new("render-at");
    let f = d.write("case.reopenscad", EXAMPLE);
    let out = d.path("at.png");
    let o = run(&["render", &f, "-D", "wall=1.2", "--at", "walls are printable", "--view", "top", "-o", &out, "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let j = json(&o);
    let at = j.get("at").unwrap();
    assert_eq!(at.get("status").and_then(|s| s.as_str()), Some("fail"));
    assert!(j.get("title").unwrap().as_str().unwrap().contains("check \"walls are printable\": FAIL thickness 1.2 < 1.6"), "{}", o.show());
    let p = at.get("points").unwrap().as_arr().unwrap()[0].as_vec3().unwrap();
    let panel = &panels(&j)[0];
    let px = pixel(panel, p);
    let r = panel.get("rect").unwrap();
    let num = |k: &str| r.get(k).unwrap().as_f64().unwrap();
    let (cx, cy) = (num("x") + num("w") / 2.0, num("y") + num("h") / 2.0);
    assert!((px[0] - cx).abs() <= 2.0 && (px[1] - cy).abs() <= 2.0, "the point is at {px:?}, the panel centre at [{cx}, {cy}]");
    // zoomed in: the frame is smaller than the part
    let k = panel.get("camera").unwrap().get("px_per_mm").unwrap().as_f64().unwrap();
    assert!(num("w") / k < 80.0, "{} mm wide", num("w") / k);
    // the marker is drawn there
    let png = Png::read(&out);
    let magenta = (-8..=8).flat_map(|dx| (-8..=8).map(move |dy| (dx, dy))).any(|(dx, dy)| {
        let c = png.at(px[0] as i64 + dx, px[1] as i64 + dy);
        c[0] > 180 && c[1] < 90 && c[2] > 120
    });
    assert!(magenta, "no marker near {px:?}");

    // a name that matches nothing, and a point instead of a name
    let o = run(&["render", &f, "--at", "no such check", "-o", &d.path("no.png")]);
    assert_eq!(o.code, 3, "{}", o.show());
    assert!(o.stderr.contains("\"lid lifts off\"") && !d.exists("no.png"), "{}", o.show());
    let o = run(&["render", &f, "--at", "[80, 0, 30]", "--view", "front", "-o", &d.path("pt.png")]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.first().contains("framed on [80.0, 0.0, 30.0]"), "{}", o.show());
}

#[test]
fn bad_arguments_exit_3_and_write_nothing() {
    let d = Dir::new("render-usage");
    let f = d.write("case.reopenscad", EXAMPLE);
    let out = d.path("x.png");
    let cases: &[(&[&str], &str)] = &[
        (&["--view", "sideways"], "--view"),
        (&["--cut", "q=1"], "AXIS=VALUE"),
        (&["--size", "10x10"], "WIDTHxHEIGHT"),
        (&["--in", "[1,2,3]"], "two corners"),
        (&["--part", "Ldi"], "did you mean `Lid`"),
        (&["--state", "open"], "no state \"open\""),
        (&["--height", "--cut", "z=1"], "one at a time"),
        (&["--diff"], "two files"),
        (&["--frobnicate"], "unknown option"),
        (&["-D", "wall=1:1:3"], "is a range"),
    ];
    for (extra, expect) in cases {
        let mut a = vec!["render", f.as_str(), "-o", out.as_str()];
        a.extend(extra.iter());
        let o = run(&a);
        assert_eq!(o.code, 3, "{extra:?}: {}", o.show());
        assert!(o.stderr.contains(expect), "{extra:?} should mention `{expect}`: {}", o.show());
        assert!(o.stdout.is_empty() && !d.exists("x.png"), "{extra:?}: {}", o.show());
    }
    let o = run(&["render"]);
    assert_eq!(o.code, 3, "{}", o.show());
    let o = run(&["render", &d.path("missing.reopenscad")]);
    assert_eq!(o.code, 3, "{}", o.show());
    let o = run(&["render", &f, "-o", &d.path("x.jpg")]);
    assert_eq!(o.code, 3, "{}", o.show());
    assert!(!d.exists("x.jpg"));
}

#[test]
fn a_design_that_does_not_build_exits_2_and_writes_nothing() {
    let d = Dir::new("render-broken");
    let f = d.write("bad.reopenscad", "size = [10, 10, 10];\ncube(sizee);\n");
    let o = run(&["render", &f]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert_eq!(o.answer(), "ERROR  did not build");
    assert!(o.stdout.contains("bad.reopenscad:2"), "{}", o.show());
    assert!(!d.exists("bad.png"));
    let o = run(&["render", &f, "--json"]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert_eq!(json(&o).get("result").and_then(|r| r.as_str()), Some("error"));
    assert!(!d.exists("bad.png"));
    // a mesh file that is not one
    let s = d.write("junk.stl", "solid\nnothing here\n");
    let o = run(&["render", &s]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(!d.exists("junk.png"));
}

#[test]
fn cuts_follow_the_view() {
    let d = Dir::new("render-cut");
    let f = d.write("case.reopenscad", EXAMPLE);
    let out = d.path("cut.png");
    let kinds = |extra: &[&str]| -> Vec<String> {
        let mut a = vec!["render", f.as_str(), "-o", out.as_str(), "--json"];
        a.extend(extra.iter());
        let o = run(&a);
        assert_eq!(o.code, 0, "{extra:?}: {}", o.show());
        panels(&json(&o)).iter().map(|p| p.get("kind").unwrap().as_str().unwrap().to_string()).collect()
    };
    // alone: the cut model beside the drawing
    assert_eq!(kinds(&["--cut", "y=20"]), ["cut view", "section"]);
    // a view along the cut axis: the drawing only
    assert_eq!(kinds(&["--part", "Lid", "--view", "top", "--cut", "z=28"]), ["section"]);
    // any other view: the cut model from there
    assert_eq!(kinds(&["--view", "front", "--cut", "z=15"]), ["cut view"]);
    // a range: one drawing per value
    assert_eq!(kinds(&["--cut", "z=0:10:30"]), ["section"; 4]);

    // the drawing of the README's lid at z=28: the plug, 75.4 mm wide, and nothing of the case
    let o = run(&["render", &f, "--part", "Lid", "--view", "top", "--cut", "z=28", "-o", &out, "--json"]);
    let j = json(&o);
    let panel = &panels(&j)[0];
    assert_eq!((panel.get("axis").and_then(|a| a.as_str()), panel.get("value").and_then(|v| v.as_f64())), (Some("z"), Some(28.0)));
    let png = Png::read(&out);
    let (a, b) = (pixel(panel, [2.3, 25.0, 28.0]), pixel(panel, [77.7, 25.0, 28.0]));
    let row = a[1].round() as i64;
    let xs: Vec<i64> = inside(panel).0.filter(|&x| png.is_ink(x, row)).collect();
    assert!((xs[0] as f64 - a[0]).abs() <= 2.0 && (*xs.last().unwrap() as f64 - b[0]).abs() <= 2.0, "plug spans {}..{}, expected {}..{}", xs[0], xs.last().unwrap(), a[0], b[0]);
}

#[test]
fn scans_overlay_and_compare() {
    let d = Dir::new("render-scan");
    let f = d.write("case.reopenscad", EXAMPLE);
    let stl = d.path("case.stl");
    let o = run(&["export", &f, "--part", "Case", "-o", &stl]);
    assert_eq!(o.code, 0, "{}", o.show());

    // a closed, modelled mesh file is a solid like any part: coloured, not a grey scan
    let out = d.path("both.png");
    let o = run(&["render", &f, &stl, "--cut", "y=20", "-o", &out, "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let j = json(&o);
    let items = j.get("items").unwrap().as_arr().unwrap();
    let scans: Vec<bool> = items.iter().map(|i| i.get("scan").unwrap().as_bool().unwrap()).collect();
    assert_eq!(scans, [false, false, false], "{}", o.show());
    assert_eq!(items[2].get("name").and_then(|n| n.as_str()), Some("case.stl"));
    assert!(items[2].get("color").and_then(|c| c.as_str()).is_some(), "{}", o.show());
    Png::read(&out);

    // the same file with one triangle missing is open: a scan, and stderr says why
    let open = d.path("open.stl");
    let bytes = std::fs::read(&stl).unwrap();
    let n = u32::from_le_bytes(bytes[80..84].try_into().unwrap());
    let mut cut = bytes[..bytes.len() - 50].to_vec();
    cut[80..84].copy_from_slice(&(n - 1).to_le_bytes());
    std::fs::write(&open, cut).unwrap();
    let o = run(&["render", &open, "--json", "-o", &d.path("open.png")]);
    assert_eq!(o.code, 0, "{}", o.show());
    let j = json(&o);
    let item = &j.get("items").unwrap().as_arr().unwrap()[0];
    assert_eq!((item.get("scan").and_then(|s| s.as_bool()), item.get("color")), (Some(true), Some(&Json::Null)), "{}", o.show());
    assert!(o.stderr.contains("open.stl is drawn as a scan (open: 3 edges"), "{}", o.show());

    // a mesh file alone: a sheet of sections, named after the file
    let o = run(&["render", &open, "--cut", "z=0:10:30"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.first().contains("4 section drawings, z=0 to 30 of 1 scan"), "{}", o.show());
    assert!(d.exists("open.png"));

    // the design with thicker walls against the file: up to 1 mm of difference, in the text too
    let o = run(&["render", &format!("{f}#Case"), &stl, "-D", "wall=3", "--diff", "-o", &d.path("diff.png")]);
    assert_eq!(o.code, 0, "{}", o.show());
    // the part asked for stays in the names
    assert!(o.first().contains("difference map, case.reopenscad#Case against case.stl"), "{}", o.show());
    let line = o.stdout.lines().nth(1).unwrap_or("");
    assert!(line.contains("deviation p95 ") && line.contains("median ") && line.contains("worst ") && line.contains("positive where case.reopenscad#Case is outside case.stl"), "{}", o.show());
    assert!(o.stdout.lines().nth(2).unwrap_or("").contains("95% of the surface of"), "the definition: {}", o.show());
    assert!(o.stdout.contains("colours span ±") && o.stdout.contains("give --range N"), "{}", o.show());
    // the numbers are the ones `compare` prints for the same pair
    let c = run(&["compare", &format!("{f}#Case"), &stl, "-D", "wall=3", "--json"]);
    assert_eq!(c.code, 0, "{}", c.show());
    let c = json(&c);
    let r = json(&run(&["render", &format!("{f}#Case"), &stl, "-D", "wall=3", "--diff", "-o", &d.path("diff.png"), "--json"]));
    let rd = r.get("deviation").unwrap();
    let n = |j: &Json, k: &str| j.get(k).unwrap().as_f64().unwrap();
    assert_eq!((n(rd, "p95"), n(rd, "p50"), n(rd, "rms"), n(rd, "samples")), (n(&c, "deviation"), n(&c, "median"), n(&c, "rms"), n(&c, "samples")));
    assert_eq!((n(rd, "min"), n(rd, "max")), (n(c.get("min").unwrap(), "deviation"), n(c.get("max").unwrap(), "deviation")));
    assert_eq!(rd.get("definition").unwrap().as_str(), c.get("definition").unwrap().as_str());
    // a fixed colour scale is used and said
    let o = run(&["render", &format!("{f}#Case"), &stl, "-D", "wall=3", "--diff", "--range", "0.5", "-o", &d.path("diff.png")]);
    assert!(o.stdout.contains("colours span ±0.5 mm (fixed by --range)"), "{}", o.show());
    assert_eq!(run(&["render", &f, "--range", "0.5", "-o", &d.path("x.png")]).code, 3);
    assert_eq!(run(&["render", &format!("{f}#Case"), &stl, "--diff", "--range", "wide", "-o", &d.path("x.png")]).code, 3);
    let o = run(&["render", &format!("{f}#Case"), &stl, "-D", "wall=3", "--diff", "-o", &d.path("diff.png"), "--json"]);
    let dev = json(&o);
    let dev = dev.get("deviation").unwrap();
    let (min, max) = (dev.get("min").unwrap().as_f64().unwrap(), dev.get("max").unwrap().as_f64().unwrap());
    // thicker walls grow into the cavity, which is outside the scanned solid's material
    assert!(min.abs() < 1e-6 && max > 0.9 && max < 1.8, "min {min} max {max}");

    let o = run(&["render", &stl, "--height", "-o", &d.path("h.png")]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.first().contains("height map"), "{}", o.show());
    Png::read(&d.path("h.png"));
}

#[test]
fn print_pose_states_and_colours() {
    let d = Dir::new("render-pose");
    let f = d.write("case.reopenscad", EXAMPLE);
    // on the bed: everything starts at z = 0 and the parts lie side by side
    let o = run(&["render", &f, "--print", "-o", &d.path("print.png"), "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let j = json(&o);
    let b = j.get("bounds").unwrap();
    let (lo, hi) = (v3(b, "min"), v3(b, "max"));
    assert_eq!(lo[2], 0.0);
    assert!((hi[2] - 30.0).abs() < 1e-9, "the lid lies flat, so the case is the tallest: {hi:?}");
    assert!(hi[0] - lo[0] > 150.0 || hi[1] - lo[1] > 100.0, "side by side: {lo:?} {hi:?}");

    // a part's own colour wins; the others take the palette by part order
    let c = d.write("colours.reopenscad", "part(\"A\") cube(10);\npart(\"B\") color(\"red\") translate([20, 0, 0]) cube(10);\npart(\"C\") translate([40, 0, 0]) cube(10);\n");
    let colours = |extra: &[&str]| -> Vec<(String, String)> {
        let out = d.path("c.png");
        let mut a = vec!["render", c.as_str(), "-o", out.as_str(), "--json"];
        a.extend(extra.iter());
        let o = run(&a);
        assert_eq!(o.code, 0, "{}", o.show());
        json(&o).get("items").unwrap().as_arr().unwrap().iter().map(|i| (i.get("name").unwrap().as_str().unwrap().to_string(), i.get("color").unwrap().as_str().unwrap().to_string())).collect()
    };
    let all = colours(&[]);
    assert_eq!(all.len(), 3);
    assert_eq!(all[1].1, "#ff0000");
    assert_ne!(all[0].1, all[2].1);
    // stable: C keeps its colour when shown alone
    assert_eq!(colours(&["--part", "C"]), [all[2].clone()]);
}

/// A box read back from a file must look like the box: every face one flat shade.
#[test]
fn an_imported_solid_is_shaded_like_the_model() {
    let d = Dir::new("render-import");
    let f = d.write("tray.reopenscad", "part(\"A\") difference() { cube([66, 46, 22]); translate([2, 2, 2]) cube([62, 42, 22]); }\n");
    let stl = d.path("tray.stl");
    assert_eq!(run(&["export", &f, "-o", &stl]).code, 0);
    let shot = |input: &str, name: &str| -> (Json, Png) {
        let out = d.path(name);
        let o = run(&["render", input, "--view", "30,25", "--size", "800x600", "-o", &out, "--json"]);
        assert_eq!(o.code, 0, "{}", o.show());
        (json(&o), Png::read(&out))
    };
    let (jm, model) = shot(&f, "model.png");
    let (js, file) = shot(&stl, "file.png");
    assert_eq!(js.get("items").unwrap().as_arr().unwrap()[0].get("scan").and_then(|s| s.as_bool()), Some(false));
    // the front wall (y = 0) and the right wall (x = 66), well inside each face
    for face in [[[8.0, 0.0, 4.0], [33.0, 0.0, 11.0], [58.0, 0.0, 18.0]], [[66.0, 6.0, 4.0], [66.0, 23.0, 11.0], [66.0, 40.0, 18.0]]] {
        let px: Vec<[u8; 3]> = face.iter().map(|p| pixel(&panels(&js)[0], *p)).map(|q| file.at(q[0].round() as i64, q[1].round() as i64)).collect();
        assert!(px[0] == px[1] && px[1] == px[2], "a flat face of the imported box has a gradient: {px:?}");
        // and it is the shade the design itself gets
        let q = pixel(&panels(&jm)[0], face[1]);
        assert_eq!(model.at(q[0].round() as i64, q[1].round() as i64), px[1]);
    }
}

#[test]
fn several_states_share_one_sheet() {
    let d = Dir::new("render-states");
    let src = "part(\"Base\") cube([40, 30, 10]);\npart(\"Lid\") translate([0, 0, 10]) cube([40, 30, 2]);\nstate(\"lifted\") move(\"Lid\", [0, 0, 20]);\nstate(\"bare\") hide(\"Lid\");\n";
    let f = d.write("lid.reopenscad", src);
    let out = d.path("states.png");
    let o = run(&["render", &f, "--state", "assembled", "--state", "lifted", "--view", "front", "-o", &out, "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let j = json(&o);
    let ps = panels(&j);
    assert_eq!(ps.iter().map(|p| p.get("state").unwrap().as_str().unwrap()).collect::<Vec<_>>(), ["assembled", "lifted"], "{}", o.show());
    assert!(ps[1].get("title").unwrap().as_str().unwrap().starts_with("LIFTED: FRONT"), "{}", o.show());
    let scale = |p: &Json| p.get("camera").unwrap().get("px_per_mm").unwrap().as_f64().unwrap();
    assert_eq!(scale(&ps[0]), scale(&ps[1]));
    // the lid is at z 10..12 assembled and 30..32 lifted, each in its own panel
    let png = Png::read(&out);
    let ink = |panel: &Json, z: f64| {
        let q = pixel(panel, [20.0, 0.0, z]);
        png.is_ink(q[0].round() as i64, q[1].round() as i64)
    };
    assert!(ink(&ps[0], 11.0) && !ink(&ps[0], 31.0), "assembled panel");
    assert!(!ink(&ps[1], 11.0) && ink(&ps[1], 31.0), "lifted panel");
    assert!(ink(&ps[0], 5.0) && ink(&ps[1], 5.0), "the base is in both");

    // `all` is every state, in the design's order; a cut gives each its section
    let o = run(&["render", &f, "--state", "all", "--cut", "x=20", "-o", &out, "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let j = json(&o);
    let ps = panels(&j);
    assert_eq!(ps.iter().map(|p| p.get("state").unwrap().as_str().unwrap()).collect::<Vec<_>>(), ["assembled", "lifted", "bare"], "{}", o.show());
    assert!(ps.iter().all(|p| p.get("kind").unwrap().as_str() == Some("section")), "{}", o.show());
    assert!(j.get("shows").unwrap().as_str().unwrap().starts_with("3 states at one scale (assembled, lifted, bare): section drawing at x=20 of 2 parts"), "{}", o.show());

    // one state still gives the ordinary sheet; mistakes are usage errors
    let o = run(&["render", &f, "--state", "lifted", "-o", &out, "--json"]);
    assert_eq!(panels(&json(&o)).len(), 4, "{}", o.show());
    for (extra, expect) in [(vec!["--state", "all", "--height"], "one `--state`"), (vec!["--state", "lifted", "--state", "nope"], "no state \"nope\""), (vec!["--state", "all", "--cut", "z=0:5:10"], "one cut value")] {
        let mut a = vec!["render", f.as_str(), "-o", out.as_str()];
        a.extend(extra.iter());
        let o = run(&a);
        assert_eq!(o.code, 3, "{extra:?}: {}", o.show());
        assert!(o.stderr.contains(expect), "{extra:?}: {}", o.show());
    }
}
