//! `export` and `measure`.

mod common;
use common::*;
use std::path::Path;

const DESIGN: &str = r##"part("Case") color("#3366cc") cube([30, 20, 10]);
part("Lid", print=[180, 0, 0]) translate([0, 0, 10]) { cube([30, 20, 2]); translate([10, 5, 2]) cube([10, 10, 3]); }
part("Sensor", ref=true) translate([40, 0, 0]) cube(5);
check(volume("Lid") > 1000, "lid has material");
"##;

/// Volume of a triangle soup, and whether it is closed: every edge is used once each way.
fn solid(tris: &[[[f64; 3]; 3]]) -> (f64, bool) {
    let key = |v: [f64; 3]| [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()];
    let mut edges: std::collections::HashMap<([u64; 3], [u64; 3]), i32> = std::collections::HashMap::new();
    let mut volume = 0.0;
    for t in tris {
        let (a, b, c) = (t[0], t[1], t[2]);
        volume += (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0;
        for (p, q) in [(a, b), (b, c), (c, a)] {
            *edges.entry((key(p), key(q))).or_insert(0) += 1;
        }
    }
    let closed = !tris.is_empty() && edges.iter().all(|((p, q), n)| *n == 1 && edges.get(&(*q, *p)) == Some(&1));
    (volume, closed)
}

/// The triangles of a binary STL.
fn stl_triangles(path: &Path) -> Vec<[[f64; 3]; 3]> {
    let b = std::fs::read(path).unwrap();
    let n = u32::from_le_bytes(b[80..84].try_into().unwrap()) as usize;
    let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as f64;
    (0..n).map(|t| [0, 1, 2].map(|v| [0, 1, 2].map(|a| f(84 + t * 50 + 12 + v * 12 + a * 4)))).collect()
}

/// The triangles of the object called `name` in a 3MF model file.
fn threemf_triangles(model: &str, name: &str) -> Vec<[[f64; 3]; 3]> {
    let from = model.find(&format!("name=\"{name}\"")).unwrap_or_else(|| panic!("no object {name}"));
    let object = &model[from..from + model[from..].find("</object>").unwrap()];
    let attr = |tag: &str, key: &str| -> f64 {
        let at = tag.find(&format!("{key}=\"")).unwrap() + key.len() + 2;
        tag[at..at + tag[at..].find('"').unwrap()].parse().unwrap()
    };
    let verts: Vec<[f64; 3]> = object.split("<vertex ").skip(1).map(|t| [attr(t, "x"), attr(t, "y"), attr(t, "z")]).collect();
    object.split("<triangle ").skip(1).map(|t| ["v1", "v2", "v3"].map(|k| verts[attr(t, k) as usize])).collect()
}

#[test]
fn stl_is_written_in_print_pose() {
    let d = Dir::new("stl");
    let f = d.write("box.reopenscad", DESIGN);
    let out = d.path("lid.stl");
    let o = run(&["export", &f, "-o", &out, "--part", "Lid"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let (lo, hi, n) = stl_bounds(Path::new(&out));
    // the count reported is the count in the file, whatever the triangulation
    assert!(o.first().starts_with(&format!("WROTE  {out}: binary STL, Lid, {n} triangles, 30.0 × 20.0 × 5.0 mm, ")), "{}", o.show());
    let (volume, closed) = solid(&stl_triangles(Path::new(&out)));
    assert!(closed && (volume - 1500.0).abs() < 1e-3, "the lid is a closed solid of 1500 mm3: closed {closed}, volume {volume}");
    // flipped by print=[180, 0, 0] and dropped onto the bed: the knob points down... the plate is on top
    assert_eq!((lo[2], hi[2]), (0.0, 5.0));
    assert_eq!((lo[0], hi[0]), (0.0, 30.0));
    assert_eq!((lo[1], hi[1]), (-20.0, 0.0));

    // several parts: one file each; the reference part is never exported
    let all = d.path("all.stl");
    let o = run(&["export", &f, "-o", &all]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.first().starts_with("WROTE  2 files, "), "{}", o.show());
    assert!(d.exists("all-Case.stl") && d.exists("all-Lid.stl") && !d.exists("all-Sensor.stl") && !d.exists("all.stl"));
    let o = run(&["export", &f, "-o", &all, "--part", "Sensor"]);
    assert_eq!(o.code, 3, "{}", o.show());
    assert!(o.stderr.contains("never exported"), "{}", o.show());
}

/// Read a stored-only zip: names and contents, with every CRC checked.
fn unzip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let u16le = |o: usize| u16::from_le_bytes(bytes[o..o + 2].try_into().unwrap()) as usize;
    let u32le = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap()) as usize;
    let end = bytes.len() - 22;
    assert_eq!(&bytes[end..end + 4], b"PK\x05\x06");
    let count = u16le(end + 10);
    let mut at = u32le(end + 16);
    let mut out = Vec::new();
    for _ in 0..count {
        assert_eq!(&bytes[at..at + 4], b"PK\x01\x02");
        assert_eq!(u16le(at + 10), 0, "stored, not compressed");
        let (crc, size, name_len, local) = (u32le(at + 16), u32le(at + 20), u16le(at + 28), u32le(at + 42));
        let name = String::from_utf8(bytes[at + 46..at + 46 + name_len].to_vec()).unwrap();
        assert_eq!(&bytes[local..local + 4], b"PK\x03\x04");
        let data_at = local + 30 + u16le(local + 26) + u16le(local + 28);
        let data = bytes[data_at..data_at + size].to_vec();
        assert_eq!(reopenscad::export::zip::crc32(&data) as usize, crc, "crc of {name}");
        out.push((name, data));
        at += 46 + name_len + u16le(at + 30) + u16le(at + 32);
    }
    out
}

#[test]
fn threemf_holds_every_part_with_its_colour() {
    let d = Dir::new("3mf");
    let f = d.write("box.reopenscad", DESIGN);
    let out = d.path("box.3mf");
    let o = run(&["export", &f, "-o", &out, "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.stdout.contains("\"result\":\"written\"") && o.stdout.contains("\"parts\":[\"Case\",\"Lid\"]"), "{}", o.stdout);
    let files = unzip(&std::fs::read(&out).unwrap());
    let names: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
    assert_eq!(names, vec!["[Content_Types].xml", "_rels/.rels", "3D/3dmodel.model"]);
    let model = String::from_utf8(files[2].1.clone()).unwrap();
    assert!(model.contains("unit=\"millimeter\""));
    assert!(model.contains("<object id=\"2\" type=\"model\" name=\"Case\" pid=\"1\" pindex=\"0\">"), "{model}");
    assert!(model.contains("displaycolor=\"#3366CCFF\""));
    assert!(model.contains("<object id=\"3\" type=\"model\" name=\"Lid\">"));
    assert!(!model.contains("Sensor"));
    // the count reported is the count in the file, and each object is the closed solid it should be
    assert_eq!(json_num(&o.stdout, "triangles"), Some(model.matches("<triangle ").count() as f64), "{}", o.stdout);
    for (name, want) in [("Case", 6000.0), ("Lid", 1500.0)] {
        let (volume, closed) = solid(&threemf_triangles(&model, name));
        assert!(closed && (volume - want).abs() < 1e-3, "{name}: closed {closed}, volume {volume}, expected {want}");
    }
    // on the plate in rows, 10 mm apart: the lid starts the second row (the layout that
    // `render --print` draws)
    assert!(model.contains("<item objectid=\"3\" transform=\"1 0 0 0 1 0 0 0 1 0 50 0\"/>"), "{model}");
}

#[test]
fn export_refuses_when_a_check_fails() {
    let d = Dir::new("refuse");
    let f = d.write("box.reopenscad", &DESIGN.replace("> 1000", "> 5000"));
    let out = d.path("box.stl");
    let o = run(&["export", &f, "-o", &out, "--part", "Lid"]);
    assert_eq!(o.code, 1, "{}", o.show());
    assert!(o.first().starts_with("REFUSED  3 parts, 0 of 1 check passed; nothing written"), "{}", o.show());
    assert!(o.stdout.contains("  fail  lid has material: volume 1500 <= 5000"), "{}", o.show());
    assert!(!d.exists("box.stl"));

    let o = run(&["export", &f, "-o", &out, "--part", "Lid", "--force"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(o.first().contains("(forced: 3 parts, 0 of 1 check passed)"), "{}", o.show());
    assert!(d.exists("box.stl"));

    // overlapping parts stop an export when the design tests for them
    let g = d.write("clash.reopenscad", "part(\"A\") cube(10);\npart(\"B\") translate([5, 0, 0]) cube(10);\ncheck(overlaps() == 0, \"clear\");\n");
    let o = run(&["export", &g, "-o", &d.path("clash.3mf")]);
    assert_eq!(o.code, 1, "{}", o.show());
    assert!(!d.exists("clash.3mf"));

    // a design that does not build writes nothing
    let h = d.write("broken.reopenscad", "cube(oops);\n");
    let o = run(&["export", &h, "-o", &d.path("broken.stl")]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(!d.exists("broken.stl"));
}

#[test]
fn measure_evaluates_expressions_and_measurement_files() {
    let d = Dir::new("measure");
    let f = d.write("box.reopenscad", &format!("wall = 2;\n{DESIGN}"));
    let o = run(&["measure", &f, "volume(\"Case\")", "bounds(\"Lid\")[1].z", "wall * 2", "overlap(\"Case\", \"Lid\")"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(o.stdout, "volume(\"Case\") = 6000\nbounds(\"Lid\")[1].z = 15\nwall * 2 = 4\noverlap(\"Case\", \"Lid\") = 0\n");

    let o = run(&["measure", &f, "volume(\"Csae\")"]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("there is no part \"Csae\"") && o.stdout.contains("did you mean"), "{}", o.show());

    // no measurement file and no expression: usage
    let o = run(&["measure", &f]);
    assert_eq!(o.code, 3, "{}", o.show());
    assert!(o.stderr.contains("box.measure.reopenscad"), "{}", o.show());

    d.write("box.measure.reopenscad", "row(\"case volume\", nominal=30*20*10, model=volume(\"Case\"));\nrow(\"lid height\", nominal=5, model=bounds(\"Lid\")[1].z - bounds(\"Lid\")[0].z + wall);\n");
    let o = run(&["measure", &f]);
    assert_eq!(o.code, 0, "{}", o.show());
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert_eq!(lines[0], "             nominal  model  difference");
    assert_eq!(lines[1], "case volume     6000   6000          +0");
    assert_eq!(lines[2], "lid height         5      7          +2");
    let o = run(&["measure", &f, "--json"]);
    assert!(o.stdout.contains("\"columns\":[\"nominal\",\"model\"]") && o.stdout.contains("{\"label\":\"lid height\",\"cells\":{\"nominal\":5,\"model\":7},\"difference\":2,\"line\":2}"), "{}", o.stdout);
}
