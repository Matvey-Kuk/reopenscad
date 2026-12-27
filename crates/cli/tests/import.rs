//! `import(file)`: small hand-written STL, OBJ, 3MF, SVG and DXF files.

mod common;
use common::*;

/// A cube from [0,0,0] to [s,s,s] as a text STL; `skip` leaves one facet out.
fn stl_cube(s: f64, skip: Option<usize>) -> String {
    let v = |i: usize| [s * (i & 1) as f64, s * ((i >> 1) & 1) as f64, s * ((i >> 2) & 1) as f64];
    let tris = [[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]];
    let mut out = String::from("solid cube\n");
    for (k, t) in tris.iter().enumerate() {
        if Some(k) == skip {
            continue;
        }
        out.push_str(" facet normal 0 0 0\n  outer loop\n");
        for i in t {
            let p = v(*i);
            out.push_str(&format!("   vertex {} {} {}\n", p[0], p[1], p[2]));
        }
        out.push_str("  endloop\n endfacet\n");
    }
    out.push_str("endsolid cube\n");
    out
}

fn measure(file: &str, exprs: &[&str]) -> Out {
    let mut args = vec!["measure", file];
    args.extend_from_slice(exprs);
    run(&args)
}

#[test]
fn stl_text_and_binary_become_solids() {
    let d = Dir::new("import-stl");
    d.write("cube.stl", &stl_cube(10.0, None));
    let f = d.write("a.reopenscad", "part(\"A\") difference() { import(\"cube.stl\"); translate([2, 2, 2]) cube(10); }\n");
    let o = measure(&f, &["volume(\"A\")", "bounds(\"A\")"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(o.stdout, "volume(\"A\") = 488\nbounds(\"A\") = [[0, 0, 0], [10, 10, 10]]\n");

    // a binary STL written by `export` reads back as the same solid
    let out = d.path("out.stl");
    assert_eq!(run(&["export", &f, "-o", &out]).code, 0);
    let g = d.write("b.reopenscad", "part(\"B\") import(\"out.stl\");\n");
    let o = measure(&g, &["volume(\"B\")"]);
    assert_eq!(o.stdout, "volume(\"B\") = 488\n", "{}", o.show());

    // a file that is wound inside-out is the same solid
    let inside_out = stl_cube(10.0, None).split(" facet").map(|f| {
        let v: Vec<&str> = f.lines().filter(|l| l.contains("vertex")).collect();
        if v.len() == 3 { f.replace(v[1], "@").replace(v[2], v[1]).replace('@', v[2]) } else { f.to_string() }
    }).collect::<Vec<_>>().join(" facet");
    d.write("flipped.stl", &inside_out);
    let h = d.write("c.reopenscad", "part(\"C\") import(\"flipped.stl\");\n");
    assert_eq!(measure(&h, &["volume(\"C\")"]).stdout, "volume(\"C\") = 1000\n");
}

#[test]
fn an_open_mesh_fails_and_names_the_open_edges() {
    let d = Dir::new("import-open");
    d.write("open.stl", &stl_cube(10.0, Some(3)));
    let f = d.write("a.reopenscad", "cube(1);\ntranslate([20, 0, 0])\n    import(\"open.stl\");\n");
    let o = run(&["check", &f]);
    assert_eq!(o.code, 2, "{}", o.show());
    let line = o.stdout.lines().nth(1).unwrap();
    assert!(line.starts_with("  error  import: \"open.stl\" is not a closed solid: 3 open edges"), "{}", o.show());
    assert!(line.contains("from [10, 0, 10] to ") || line.contains("from [0, 10, 10] to ") || line.contains("from [10, 10, 10] to "), "{}", o.show());
    assert!(line.contains(" at [") && line.ends_with("a.reopenscad:3"), "{}", o.show());

    // a missing file and a file that is not a mesh
    let g = d.write("b.reopenscad", "import(\"nothing.stl\");\n");
    let o = run(&["check", &g]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("import: cannot read \"nothing.stl\"") && o.stdout.contains("b.reopenscad:1"), "{}", o.show());
    d.write("junk.stl", "this is not a mesh");
    let o = run(&["check", &d.write("c.reopenscad", "import(\"junk.stl\");\n")]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.stdout.contains("cannot read \"junk.stl\": it is neither a binary STL"), "{}", o.show());
}

#[test]
fn editing_an_imported_file_rebuilds_what_uses_it() {
    let d = Dir::new("import-cache");
    d.write("cube.stl", &stl_cube(10.0, None));
    let f = d.write("a.reopenscad", "part(\"A\") union() { import(\"cube.stl\"); translate([5, 5, 5]) cube(10); }\n");
    assert_eq!(measure(&f, &["volume(\"A\")"]).stdout, "volume(\"A\") = 1875\n");
    d.write("cube.stl", &stl_cube(20.0, None));
    assert_eq!(measure(&f, &["volume(\"A\")"]).stdout, "volume(\"A\") = 8000\n", "the cache must not serve the old file");
}

#[test]
fn obj_with_quads_and_3mf_with_components() {
    let d = Dir::new("import-obj");
    // quads, negative indexes, texture slots and a comment
    d.write(
        "box.obj",
        "# a 2 x 3 x 4 box\nv 0 0 0\nv 2 0 0\nv 2 3 0\nv 0 3 0\nv 0 0 4\nv 2 0 4\nv 2 3 4\nv 0 3 4\nf 4 3 2 1\nf 5/1 6/2 7/3 8/4\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf -5 -8 -4 -1\n",
    );
    std::fs::copy(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/two-cubes-deflate.3mf"), d.0.join("two.3mf")).unwrap();
    let f = d.write("a.reopenscad", "part(\"Box\") import(\"box.obj\");\npart(\"Two\") translate([50, 0, 0]) import(\"two.3mf\");\n");
    let o = measure(&f, &["volume(\"Box\")", "volume(\"Two\")", "bounds(\"Two\")"]);
    assert_eq!(o.code, 0, "{}", o.show());
    // the 3MF is in centimetres: two 10 mm cubes, 30 mm apart, lifted 5 mm
    assert_eq!(o.stdout, "volume(\"Box\") = 24\nvolume(\"Two\") = 2000\nbounds(\"Two\") = [[50, 0, 5], [90, 10, 15]]\n");

    // the 3MF that `export` writes reads back
    let out = d.path("out.3mf");
    assert_eq!(run(&["export", &f, "-o", &out, "--part", "Box"]).code, 0);
    let g = d.write("b.reopenscad", "part(\"Again\") import(\"out.3mf\");\n");
    assert_eq!(measure(&g, &["volume(\"Again\")"]).stdout, "volume(\"Again\") = 24\n");
}

#[test]
fn svg_shapes_paths_units_and_fill_rules() {
    let d = Dir::new("import-svg");
    // a page of 40 x 30 mm drawn in a 400 x 300 viewBox: 0.1 mm per unit
    d.write(
        "plate.svg",
        r##"<?xml version="1.0"?>
<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="30mm" viewBox="0 0 400 300">
  <!-- outer plate with a square window, as one even-odd path -->
  <path fill-rule="evenodd" d="M0 0 H400 V300 H0 Z m100 100 h100 v100 h-100 z"/>
  <g transform="translate(300 150)"><circle r="50"/></g>
</svg>"##,
    );
    let f = d.write("a.reopenscad", "part(\"Plate\") linear_extrude(2) import(\"plate.svg\", $fe=0.001);\n");
    let o = run(&["check", &f, "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    // 40 x 30 minus a 10 x 10 window; the circle lies inside the plate and adds nothing
    let v = json_num(&o.stdout, "volume").unwrap();
    assert!((v - (1200.0 - 100.0) * 2.0).abs() < 1e-6, "{v}");
    // y is flipped: the window sits 10..20 mm from the top, so also 10..20 from the bottom
    let o = measure(&f, &["bounds(\"Plate\")"]);
    assert_eq!(o.stdout, "bounds(\"Plate\") = [[0, 0, 0], [40, 30, 2]]\n");

    // curves: a circle from arcs, a rounded rectangle, and cubic and quadratic curves
    d.write(
        "curves.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="100mm" height="100mm">
  <circle cx="20" cy="20" r="10"/>
  <rect x="50" y="10" width="40" height="20" rx="5"/>
  <ellipse cx="30" cy="70" rx="20" ry="10" transform="rotate(30 30 70)"/>
  <path d="M60 60 C60 50 80 50 80 60 S 100 70 80 80 Q 70 90 60 80 T 60 60 Z"/>
  <polygon points="2,98 10,98 6,90"/>
</svg>"##,
    );
    let g = d.write("b.reopenscad", "s = 1;\npart(\"C\") linear_extrude(1) import(\"curves.svg\", $fe=0.0005);\n");
    let o = run(&["check", &g, "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let v = json_num(&o.stdout, "volume").unwrap();
    let pi = std::f64::consts::PI;
    let known = pi * 100.0 + (800.0 - (4.0 - pi) * 25.0) + pi * 200.0 + 32.0;
    // the free-form path encloses 743.333 mm2 (worked out separately from its Bezier formulas)
    assert!((v - (known + 743.333)).abs() < 0.2, "volume {v}, expected {}", known + 743.333);

    // even-odd against nonzero on the same overlapping squares
    for (rule, area) in [("nonzero", 175.0), ("evenodd", 150.0)] {
        d.write("r.svg", &format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 20 20\" width=\"20mm\" height=\"20mm\"><path style=\"fill:#000;fill-rule:{rule}\" d=\"M0 0h10v10h-10z M5 5h10v10h-10z\"/></svg>"));
        let h = d.write("c.reopenscad", "part(\"R\") import(\"r.svg\");\n");
        assert_eq!(measure(&h, &["area(\"R\")"]).stdout, format!("area(\"R\") = {area}\n"), "{rule}");
    }

    // no unit: CSS pixels, 96 to the inch
    d.write("px.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"96\" height=\"48\"/></svg>");
    let h = d.write("d.reopenscad", "part(\"P\") import(\"px.svg\");\n");
    assert_eq!(measure(&h, &["bounds(\"P\")"]).stdout, "bounds(\"P\") = [[0, -12.7], [25.4, 0]]\n");
}

fn dxf(entities: &str) -> String {
    format!("0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n")
}

fn line(a: [f64; 2], b: [f64; 2]) -> String {
    format!("0\nLINE\n8\n0\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n", a[0], a[1], b[0], b[1])
}

#[test]
fn dxf_pieces_chain_into_closed_loops() {
    let d = Dir::new("import-dxf");
    // a 40 x 20 plate from four lines given out of order and in mixed directions, a round
    // hole, and a slot drawn as a closed polyline with two bulges (half circles)
    let mut e = String::new();
    e += &line([0.0, 0.0], [40.0, 0.0]);
    e += &line([40.0, 20.0], [0.0, 20.0]);
    e += &line([0.0, 0.0], [0.0, 20.0]);
    e += &line([40.0, 20.0], [40.0, 0.0]);
    e += "0\nCIRCLE\n10\n10\n20\n10\n40\n4\n";
    e += "0\nLWPOLYLINE\n90\n4\n70\n1\n10\n22\n20\n8\n10\n32\n20\n8\n42\n1\n10\n32\n20\n12\n10\n22\n20\n12\n42\n1\n";
    d.write("plate.dxf", &dxf(&e));
    let f = d.write("a.reopenscad", "part(\"Plate\") import(\"plate.dxf\", $fe=0.0005);\n");
    let o = measure(&f, &["area(\"Plate\")", "bounds(\"Plate\")"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let area: f64 = o.stdout.lines().next().unwrap().rsplit(' ').next().unwrap().parse().unwrap();
    let pi = std::f64::consts::PI;
    let want = 800.0 - pi * 16.0 - (40.0 + pi * 4.0);
    assert!((area - want).abs() < 0.02, "area {area}, want {want}");
    assert!(o.stdout.contains("bounds(\"Plate\") = [[0, 0], [40, 20]]"), "{}", o.show());

    // an arc and lines: a D shape; inches through $INSUNITS
    let mut e = String::new();
    e += &line([0.0, -1.0], [0.0, 1.0]);
    e += "0\nARC\n10\n0\n20\n0\n40\n1\n50\n270\n51\n90\n";
    d.write("d.dxf", &format!("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n1\n0\nENDSEC\n{}", dxf(&e)));
    let g = d.write("b.reopenscad", "part(\"D\") import(\"d.dxf\", $fe=0.0005);\n");
    let o = measure(&g, &["area(\"D\")"]);
    let area: f64 = o.stdout.trim().rsplit(' ').next().unwrap().parse().unwrap();
    assert!((area - pi / 2.0 * 25.4 * 25.4).abs() < 0.05, "{}", o.show());

    // a clamped cubic spline closing a shape with a line, and an old-style POLYLINE
    let mut e = String::new();
    e += "0\nSPLINE\n70\n8\n71\n3\n72\n8\n73\n4\n40\n0\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n40\n1\n10\n0\n20\n0\n10\n0\n20\n10\n10\n10\n20\n10\n10\n10\n20\n0\n";
    e += &line([10.0, 0.0], [0.0, 0.0]);
    e += "0\nPOLYLINE\n66\n1\n70\n1\n0\nVERTEX\n10\n20\n20\n0\n0\nVERTEX\n10\n30\n20\n0\n0\nVERTEX\n10\n30\n20\n10\n0\nSEQEND\n";
    d.write("s.dxf", &dxf(&e));
    let h = d.write("c.reopenscad", "part(\"S\") import(\"s.dxf\", $fe=0.0005);\n");
    let o = measure(&h, &["area(\"S\")"]);
    let area: f64 = o.stdout.trim().rsplit(' ').next().unwrap().parse().unwrap();
    // the Bezier arch over a 10 mm base has area 3/20 * 2 * 10 * 10 * ... = 60; plus a triangle of 50
    assert!((area - 110.0).abs() < 0.02, "{}", o.show());
}

#[test]
fn a_dxf_outline_that_does_not_close_names_the_gap() {
    let d = Dir::new("import-dxf-open");
    let mut e = String::new();
    e += &line([0.0, 0.0], [40.0, 0.0]);
    e += &line([40.0, 0.0], [40.0, 20.0]);
    e += &line([40.0, 20.0], [0.0, 20.0]);
    e += &line([0.0, 20.0], [0.0, 0.5]);
    d.write("open.dxf", &dxf(&e));
    let f = d.write("a.reopenscad", "linear_extrude(2)\n    import(\"open.dxf\");\n");
    let o = run(&["check", &f]);
    assert_eq!(o.code, 2, "{}", o.show());
    let l = o.stdout.lines().nth(1).unwrap();
    assert!(l.contains("import: cannot read \"open.dxf\": the outline that starts with the LINE at line 5 is not closed: it ends at [0, 0.5] (the LINE at line 41), 0.5 mm from its start at [0, 0]"), "{}", o.show());
    assert!(l.ends_with("a.reopenscad:2"), "{}", o.show());
}
