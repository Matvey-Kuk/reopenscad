mod common;
use common::*;
use reopenscad_render::section::{chain, loop_area, section_segments};
use reopenscad_render::*;

fn bare(w: u32, h: u32, what: What) -> RenderSpec {
    RenderSpec { annotate: false, ..RenderSpec::sized(w, h).what(what) }
}

fn lum(p: [u8; 4]) -> f64 {
    0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64
}

fn is_white(p: [u8; 4]) -> bool {
    p[0] > 250 && p[1] > 250 && p[2] > 250
}

fn close(a: [u8; 4], b: Rgb, tol: i32) -> bool {
    (0..3).all(|k| (a[k] as i32 - b[k] as i32).abs() <= tol)
}

/// Longest run of pixels satisfying `f` on row `y`.
fn run_on_row(img: &Image, y: u32, f: impl Fn([u8; 4]) -> bool) -> (u32, u32) {
    let (mut best, mut start) = ((0, 0), None);
    for x in 0..=img.width {
        let on = x < img.width && f(img.pixel(x, y));
        match (on, start) {
            (true, None) => start = Some(x),
            (false, Some(s)) => {
                if x - s > best.1 - best.0 {
                    best = (s, x);
                }
                start = None;
            }
            _ => {}
        }
    }
    best
}

#[test]
fn cube_top_view_is_a_square_of_the_right_pixel_size() {
    let cube = boxm([5.0, 5.0, 0.0], [25.0, 25.0, 20.0]);
    let scene = Scene::new("cube").with(Item::new("Cube", &cube));
    // Bare view: 20 mm fitted to 400 px with the 4 % margin.
    let out = render(&scene, &bare(400, 400, What::View(View::Top))).unwrap();
    let cam = out.panels[0].camera;
    assert!((cam.scale - 400.0 / (20.0 * 1.04)).abs() < 1e-9, "scale {}", cam.scale);
    let want = 20.0 * cam.scale;
    let (a, b) = run_on_row(&out.image, 200, |p| !is_white(p));
    assert!(((b - a) as f64 - want).abs() <= 1.5, "row run {a}..{b}, want {want}");
    // Columns too, and the square sits where the camera says the corners are.
    let rows = (0..400).filter(|y| !is_white(out.image.pixel(200, *y))).count();
    assert!((rows as f64 - want).abs() <= 1.5, "column run {rows}, want {want}");
    let c = cam.world_to_px([5.0, 25.0, 20.0]).unwrap();
    assert!((c[0] - a as f64).abs() <= 1.0, "left edge {a} vs projected {}", c[0]);

    // Annotated sheet: the same holds inside each ruler panel, at its own scale.
    let out = render(&scene, &RenderSpec::default()).unwrap();
    assert_eq!(out.bounds, ([5.0, 5.0, 0.0], [25.0, 25.0, 20.0]));
    for p in out.panels.iter().filter(|p| !p.title.starts_with("ISO")) {
        let y = (p.plot.y + p.plot.h / 2) as u32;
        let blue = |px: [u8; 4]| px[2] > px[0].saturating_add(40) && !is_white(px);
        let (a, b) = run_on_row(&out.image, y, blue);
        let want = 20.0 * p.camera.scale;
        assert!(((b - a) as f64 - want).abs() <= 2.0, "{}: run {a}..{b}, want {want}", p.title);
    }
    // Top, front and right share one scale so they can be compared.
    assert_eq!(out.panels[0].camera.scale, out.panels[2].camera.scale);
    assert_eq!(out.panels[0].camera.scale, out.panels[3].camera.scale);
}

#[test]
fn scale_bar_length_matches_the_scale() {
    let cube = boxm([0.0; 3], [80.0, 50.0, 30.0]);
    let scene = Scene::new("cube").with(Item::new("Cube", &cube));
    let out = render(&scene, &RenderSpec::default()).unwrap();
    assert_eq!(out.panels.len(), 4);
    for p in &out.panels {
        let (x0, x1, y, mm) = p.scale_bar.expect("every panel has a scale bar");
        assert_eq!(x1 - x0, (mm * p.camera.scale).round() as i32, "{}", p.title);
        // The bar is really drawn there, black, and nowhere longer.
        for x in x0..x1 {
            assert_eq!(out.image.pixel(x as u32, y as u32), [0, 0, 0, 255], "{} at {x}", p.title);
        }
        assert_ne!(out.image.pixel((x0 - 1) as u32, y as u32), [0, 0, 0, 255]);
        assert_ne!(out.image.pixel(x1 as u32, y as u32), [0, 0, 0, 255]);
    }
}

#[test]
fn tube_section_is_a_ring_with_the_right_radii() {
    let t = tube(10.0, 15.0, 0.0, 30.0, 256);
    // Exact outlines: two closed loops with the areas of the two circles.
    let segs = section_segments(&t.verts, &t.tris, 2, 15.0, true);
    let loops = chain(&segs);
    assert_eq!(loops.len(), 2);
    assert!(loops.iter().all(|l| l.closed));
    let mut areas: Vec<f64> = loops.iter().map(|l| loop_area(l, 2).abs()).collect();
    areas.sort_by(f64::total_cmp);
    assert!((areas[0] - std::f64::consts::PI * 100.0).abs() < 0.1, "{areas:?}");
    assert!((areas[1] - std::f64::consts::PI * 225.0).abs() < 0.2, "{areas:?}");
    // Opposite orientations, so a non-zero fill leaves the bore empty.
    assert!(loop_area(&loops[0], 2) * loop_area(&loops[1], 2) < 0.0);

    let scene = Scene::new("tube").with(Item::new("Tube", &t));
    let spec = RenderSpec::sized(800, 800).what(What::Cut { axis: Axis::Z, values: vec![15.0], view: None, style: CutStyle::Drawing });
    let out = render(&scene, &spec).unwrap();
    let p = &out.panels[0];
    assert_eq!(p.kind, PanelKind::Section { axis: Axis::Z, value: 15.0 });
    let c = p.camera.world_to_px([0.0, 0.0, 15.0]).unwrap();
    let s = p.camera.scale;
    let filled = |r: f64, ang: f64| {
        let (x, y) = (c[0] + r * s * ang.cos(), c[1] - r * s * ang.sin());
        !is_white(out.image.pixel(x as u32, y as u32)) && lum(out.image.pixel(x as u32, y as u32)) < 235.0
    };
    for k in 0..16 {
        let a = 0.2 + k as f64 * std::f64::consts::TAU / 16.0;
        assert!(!filled(10.0 - 2.5 / s, a), "bore must be empty just inside r=10 (angle {a})");
        assert!(filled(10.0 + 2.5 / s, a), "wall must be filled just outside r=10 (angle {a})");
        assert!(filled(15.0 - 2.5 / s, a), "wall must be filled just inside r=15 (angle {a})");
        assert!(!filled(15.0 + 2.5 / s, a), "outside must be empty just past r=15 (angle {a})");
    }
    // Measured along the centre row: the wall is 5 mm thick, the bore 20 mm.
    // Measured along a row just off the centre line (which carries the zero
    // grid line): the wall is 5 mm thick.
    let row = c[1] as u32 - 4;
    let x_of = |mm: f64| (c[0] + mm * s) as u32;
    let wall = (x_of(9.0)..x_of(16.0)).filter(|x| lum(out.image.pixel(*x, row)) < 215.0).count() as f64;
    assert!((wall - 5.0 * s).abs() <= 2.5, "wall {wall} px, want {}", 5.0 * s);
}

#[test]
fn section_at_the_bottom_or_top_face_still_gives_the_outline() {
    let b = boxm([0.0; 3], [10.0, 20.0, 30.0]);
    for (z, up) in [(0.0, true), (30.0, false)] {
        let loops = chain(&section_segments(&b.verts, &b.tris, 2, z, up));
        assert_eq!(loops.len(), 1, "z={z}");
        assert!(loops[0].closed);
        assert!((loop_area(&loops[0], 2).abs() - 200.0).abs() < 1e-9);
    }
    assert!(section_segments(&b.verts, &b.tris, 2, 31.0, false).is_empty());
}

#[test]
fn open_scan_sections_are_open_polylines_drawn_as_lines() {
    let scan = vat([60.0, 40.0], 12.0, 50.0, 3.0, 3.0, 120, 10, true, 0.0);
    assert!(scan.validate().is_err(), "the scan fixture must be an open mesh");
    let loops = chain(&section_segments(&scan.verts, &scan.tris, 1, 0.0, true));
    assert!(!loops.is_empty() && loops.iter().all(|l| !l.closed), "a cut through the open underside gives open lines");
    let scene = Scene::new("scan").with(Item::scan("scan", &scan));
    let spec = RenderSpec::sized(900, 700).what(What::Cut { axis: Axis::Y, values: vec![0.0], view: None, style: CutStyle::Drawing });
    let out = render(&scene, &spec).unwrap();
    let p = &out.panels[0];
    // Inside the tub, between the walls and above the floor: nothing is filled.
    let inside = p.camera.world_to_px([5.3, 0.0, 25.0]).unwrap();
    let px = out.image.pixel(inside[0] as u32, inside[1] as u32);
    assert!(lum(px) > 220.0, "interior was filled: {px:?}");
    // In the middle of the floor's thickness: not filled either (a solid would be).
    let floor = p.camera.world_to_px([10.3, 0.0, 1.5]).unwrap();
    assert!(lum(out.image.pixel(floor[0] as u32, floor[1] as u32)) > 220.0);
    // The inner floor line itself is there, dark.
    let line = p.camera.world_to_px([10.3, 0.0, 3.0]).unwrap();
    let dark = (-2..=2).any(|d| lum(out.image.pixel(line[0] as u32, (line[1] as i32 + d) as u32)) < 150.0);
    assert!(dark, "floor line missing");
}

#[test]
fn difference_of_a_sphere_and_a_half_mm_larger_sphere_reads_half_a_mm() {
    let a = sphere([0.0; 3], 10.0, 64);
    let b = sphere([0.0; 3], 10.5, 64);
    let scene = Scene::new("spheres").with(Item::new("A", &a)).with(Item::new("B", &b));
    let spec = RenderSpec::sized(1000, 800).what(What::DiffMap { a: 0, b: 1, range: Some(1.0), view: None });
    let out = render(&scene, &spec).unwrap();
    let d = out.diff.unwrap();
    // A lies inside B, so the signed deviation is -0.5 everywhere.
    for v in [d.min, d.p05, d.p50, d.p95, d.max, d.mean] {
        assert!((v + 0.5).abs() < 0.02, "{d:?}");
    }
    assert!((d.rms - 0.5).abs() < 0.02);
    // Every covered pixel carries the colour for -0.5 on a +-1 scale.
    let want = diverging(-0.5);
    for p in &out.panels {
        let c = p.camera.world_to_px([0.0; 3]).unwrap();
        let s = p.camera.scale;
        for (dx, dy) in [(0.0, 0.0), (6.0, 0.0), (-6.0, 3.0), (0.0, -7.0), (4.0, 5.0)] {
            let px = out.image.pixel((c[0] + dx * s) as u32, (c[1] + dy * s) as u32);
            assert!(close(px, want, 8), "{}: {px:?} vs {want:?}", p.title);
        }
    }
    // The other way round it is +0.5.
    let spec = RenderSpec::sized(600, 500).what(What::DiffMap { a: 1, b: 0, range: None, view: Some(View::Front) });
    let d = render(&scene, &spec).unwrap().diff.unwrap();
    assert!((d.p50 - 0.5).abs() < 0.02 && (d.min - 0.5).abs() < 0.02 && (d.max - 0.5).abs() < 0.02, "{d:?}");
}

#[test]
fn nearest_surface_matches_brute_force() {
    let m = vat([60.0, 40.0], 12.0, 50.0, 3.0, 3.0, 90, 8, false, 0.0);
    let idx = SurfaceIndex::build(&m.verts, &m.tris);
    let mut seed = 12345u64;
    let mut rnd = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as f64 / (1u64 << 31) as f64
    };
    for _ in 0..300 {
        let p = [rnd() * 160.0 - 80.0, rnd() * 120.0 - 60.0, rnd() * 80.0 - 15.0];
        let mut best = f64::INFINITY;
        for t in &m.tris {
            let q = reopenscad_render::nearest::closest_on_triangle(p, m.verts[t[0] as usize], m.verts[t[1] as usize], m.verts[t[2] as usize]);
            best = best.min(((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt());
        }
        let h = idx.nearest(p).unwrap();
        assert!((h.dist - best).abs() < 1e-9, "{p:?}: {} vs {best}", h.dist);
    }
    // Sign: inside the wall material is negative, in the cavity and outside positive.
    assert!(idx.nearest([0.0, 0.0, 1.5]).unwrap().signed < 0.0);
    assert!(idx.nearest([0.0, 0.0, 20.0]).unwrap().signed > 0.0);
    assert!(idx.nearest([100.0, 0.0, 20.0]).unwrap().signed > 0.0);
    // A box corner region, where the nearest feature is an edge or a vertex.
    let b = boxm([0.0; 3], [10.0, 10.0, 10.0]);
    let idx = SurfaceIndex::build(&b.verts, &b.tris);
    let h = idx.nearest([12.0, 13.0, 14.0]).unwrap();
    assert!((h.signed - (4.0f64 + 9.0 + 16.0).sqrt()).abs() < 1e-12);
    assert!((idx.nearest([9.0, 9.5, 9.9]).unwrap().signed + 0.1).abs() < 1e-12);
    assert!(idx.nearest([12.0, 5.0, 11.0]).unwrap().signed > 0.0);
}

#[test]
fn edge_lines_follow_the_cube_edges_and_not_its_faces() {
    let lo = [0.0, 0.0, 0.0];
    let hi = [30.0, 40.0, 50.0];
    let cube = boxm(lo, hi);
    let scene = Scene::new("cube").with(Item::new("Cube", &cube).color([230, 230, 230]));
    // A generic direction, so hidden edges do not project onto visible ones.
    let view = View::AzEl { az: 30.0, el: 20.0 };
    let out = render(&scene, &bare(600, 600, What::View(view))).unwrap();
    let cam = out.panels[0].camera;
    let img = &out.image;
    let at = |p: [f64; 3]| {
        let q = cam.world_to_px(p).unwrap();
        (q[0] as i32, q[1] as i32)
    };
    let darkest = |p: [f64; 3], r: i32| {
        let (x, y) = at(p);
        let mut m = 255.0f64;
        for dy in -r..=r {
            for dx in -r..=r {
                m = m.min(lum(img.pixel((x + dx) as u32, (y + dy) as u32)));
            }
        }
        m
    };
    // The camera sits towards +X, -Y, +Z; the corner (lo.x, hi.y, lo.z) is hidden.
    let corner = |i: usize| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
    let hidden = 2usize;
    let (mut drawn, mut skipped) = (0, 0);
    for i in 0..8 {
        for k in 0..3 {
            if i >> k & 1 == 1 {
                continue;
            }
            let (a, b) = (corner(i), corner(i | 1 << k));
            for f in [0.3, 0.5, 0.7] {
                let p = [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * f);
                if i == hidden || (i | 1 << k) == hidden {
                    // Behind the cube: the face in front must be undisturbed.
                    assert!(darkest(p, 1) > 90.0, "a hidden edge shows through at {p:?}");
                    skipped += 1;
                } else {
                    assert!(darkest(p, 2) < 75.0, "no edge line at {p:?}: {}", darkest(p, 2));
                    drawn += 1;
                }
            }
        }
    }
    assert_eq!((drawn, skipped), (27, 9));
    // Flat faces: one uniform colour each, no lines across the triangle diagonals.
    let mut shades = Vec::new();
    for c in [[15.0, 20.0, 50.0], [15.0, 0.0, 25.0], [30.0, 20.0, 25.0]] {
        let (x, y) = at(c);
        let mid = img.pixel(x as u32, y as u32);
        for dy in -12..=12 {
            for dx in -12..=12 {
                assert_eq!(img.pixel((x + dx) as u32, (y + dy) as u32), mid, "face around {c:?} is not flat");
            }
        }
        shades.push(lum(mid));
    }
    // The fixed light tells the three faces apart: top brightest, right darkest.
    assert!(shades[0] > shades[1] + 5.0 && shades[1] > shades[2] + 15.0, "{shades:?}");
    // Exactly the outline and the creases are dark: count dark pixels against the edge length.
    let dark = (0..600 * 600).filter(|i| lum(img.pixel(i % 600, i / 600)) < 75.0).count() as f64;
    let mut len = 0.0;
    for i in 0..8 {
        for k in 0..3 {
            if i >> k & 1 == 0 && i != hidden && (i | 1 << k) != hidden {
                let (a, b) = (cam.world_to_px(corner(i)).unwrap(), cam.world_to_px(corner(i | 1 << k)).unwrap());
                len += ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
            }
        }
    }
    assert!(dark > 0.5 * len && dark < 2.5 * len, "{dark} dark pixels for {len} px of edges");
    // With edges off the edge pixels are just face colour.
    let mut spec = bare(600, 600, What::View(view));
    spec.edges = false;
    let plain = render(&scene, &spec).unwrap();
    assert_eq!((0..600 * 600).filter(|i| lum(plain.image.pixel(i % 600, i / 600)) < 75.0).count(), 0);
}

#[test]
fn rendering_is_deterministic() {
    let plate = plate_with_hole([0.0; 3], [60.0, 40.0, 8.0], [18.0, 22.0], 6.0, 24);
    let scan = vat([30.0, 20.0], 6.0, 20.0, 2.0, 3.0, 200, 20, true, 0.2);
    let scene = Scene::new("d").with(Item::new("Plate", &plate)).with(Item::scan("scan", &scan).opacity(0.6)).mark(Marker::point("here", [18.0, 22.0, 8.0]));
    for what in [
        What::Sheet,
        What::Cut { axis: Axis::Y, values: vec![20.0], view: None, style: CutStyle::Auto },
        What::HeightMap,
        What::DiffMap { a: 0, b: 1, range: None, view: None },
    ] {
        let spec = RenderSpec::sized(900, 700).what(what);
        let a = render(&scene, &spec).unwrap();
        let b = render(&scene, &spec).unwrap();
        assert!(a.image == b.image, "pixels differ between runs for {:?}", spec.what);
        assert_eq!(a.image.to_png(), b.image.to_png());
    }
}

#[test]
fn png_round_trips_and_checks_crc() {
    let cube = boxm([0.0; 3], [80.0, 50.0, 30.0]);
    let s = sphere([40.0, 25.0, 45.0], 14.0, 24);
    let scene = Scene::new("png").with(Item::new("Cube", &cube)).with(Item::new("Ball", &s));
    let out = render(&scene, &RenderSpec::sized(2000, 2000)).unwrap();
    let png = out.image.to_png();
    assert!(png.len() < 400_000, "a 2000x2000 sheet should be far below a megabyte, got {}", png.len());
    let (w, h, rgba) = decode_png(&png).unwrap();
    assert_eq!((w, h), (2000, 2000));
    assert!(rgba == out.image.data, "decoded pixels differ");
    // Any damaged byte is caught by a chunk CRC (or the stream checks).
    for at in [20, png.len() / 2, png.len() - 20] {
        let mut bad = png.clone();
        bad[at] ^= 0x10;
        assert!(decode_png(&bad).is_err(), "corruption at {at} went unnoticed");
    }
    // RGBA with real alpha and noise (literals, not just long matches).
    let (w, h) = (97u32, 61u32);
    let mut x = 7u32;
    let data: Vec<u8> = (0..w * h * 4)
        .map(|i| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            if i % 200 < 120 { (x >> 24) as u8 } else { (i / 7) as u8 }
        })
        .collect();
    let png = encode_png(w, h, &data, true);
    assert_eq!(decode_png(&png).unwrap(), (w, h, data));
    assert_eq!(png::crc32(b"123456789"), 0xcbf4_3926);
    assert_eq!(png::adler32(b"Wikipedia"), 0x11e6_0398);
}

#[test]
fn cut_view_caps_the_solid_and_removes_the_near_side() {
    let cube = boxm([0.0; 3], [40.0, 40.0, 40.0]);
    let scene = Scene::new("cube").with(Item::new("Cube", &cube));
    let cut = |view| bare(400, 400, What::Cut { axis: Axis::Z, values: vec![10.0], view: Some(view), style: CutStyle::Clipped });
    // From the front the part above z=10 is gone.
    let out = render(&scene, &cut(View::Front)).unwrap();
    let cam = out.panels[0].camera;
    let px = |p: [f64; 3]| {
        let q = cam.world_to_px(p).unwrap();
        out.image.pixel(q[0] as u32, q[1] as u32)
    };
    assert!(is_white(px([20.0, 0.0, 25.0])), "material above the cut was not removed");
    assert!(!is_white(px([20.0, 0.0, 5.0])));
    // From the top the whole 40x40 footprint is cap: light tint with hatch lines.
    let out = render(&scene, &cut(View::Top)).unwrap();
    let cam = out.panels[0].camera;
    let c = cam.world_to_px([20.0, 20.0, 10.0]).unwrap();
    let base = PALETTE[0];
    let (mut light, mut hatch) = (0, 0);
    for d in 0..60 {
        let p = out.image.pixel(c[0] as u32 + d, c[1] as u32);
        assert!(!is_white(p));
        if lum(p) > lum([base[0], base[1], base[2], 255]) + 30.0 {
            light += 1;
        } else {
            hatch += 1;
        }
    }
    assert!(light > 30 && hatch >= 5, "cap should be a light fill with hatch lines: {light} light, {hatch} hatch");
    // Touching parts: each cap takes its own part's colour, also where the
    // parts share a face.
    let plate = boxm([0.0; 3], [40.0, 40.0, 8.0]);
    let block = boxm([10.0, 10.0, 8.0], [30.0, 30.0, 20.0]);
    let two = Scene::new("two").with(Item::new("Plate", &plate)).with(Item::new("Block", &block));
    let out = render(&two, &bare(600, 600, What::Cut { axis: Axis::Y, values: vec![20.0], view: Some(View::Iso), style: CutStyle::Clipped })).unwrap();
    let cam = out.panels[0].camera;
    for z in [9.0, 12.0, 15.0, 19.0] {
        for x in [11.0, 16.0, 20.0, 24.0, 29.0] {
            let q = cam.world_to_px([x, 20.0, z]).unwrap();
            let p = out.image.pixel(q[0] as u32, q[1] as u32);
            assert!(p[0] > p[2], "block cap at x={x} z={z} should be orange-tinted, got {p:?}");
        }
    }
    let q = cam.world_to_px([20.0, 20.0, 4.0]).unwrap();
    let p = out.image.pixel(q[0] as u32, q[1] as u32);
    assert!(p[2] > p[0], "plate cap should be blue-tinted, got {p:?}");
    // An open scan is clipped but never capped.
    let scan = vat([30.0, 20.0], 6.0, 20.0, 2.0, 3.0, 120, 10, true, 0.0);
    let scene = Scene::new("scan").with(Item::scan("scan", &scan));
    let out = render(&scene, &bare(400, 400, What::Cut { axis: Axis::Z, values: vec![10.0], view: Some(View::Top), style: CutStyle::Clipped })).unwrap();
    let cam = out.panels[0].camera;
    // Looking down into the wall's thickness there is no cap: the open underside shows through as background.
    let q = cam.world_to_px([29.0, 0.0, 10.0]).unwrap();
    assert!(is_white(out.image.pixel(q[0] as u32, q[1] as u32)), "a scan must not be capped");
}

#[test]
fn height_map_colours_follow_z() {
    let st = stairs(3, 10.0, 6.0, 20.0);
    let scene = Scene::new("stairs").with(Item::new("Stairs", &st));
    let out = render(&scene, &RenderSpec::sized(1000, 700).what(What::HeightMap)).unwrap();
    let cam = out.panels[0].camera;
    for (x, z) in [(25.0, 6.0), (15.0, 12.0), (5.0, 18.0)] {
        let q = cam.world_to_px([x, 10.0, z]).unwrap();
        let px = out.image.pixel(q[0] as u32, q[1] as u32);
        assert!(close(px, sequential(z / 18.0), 3), "z={z}: {px:?} vs {:?}", sequential(z / 18.0));
    }
}

#[test]
fn scans_are_light_grey_and_models_strongly_coloured() {
    let model = boxm([0.0; 3], [20.0, 20.0, 20.0]);
    let scan = boxm([30.0, 0.0, 0.0], [50.0, 20.0, 20.0]);
    let ghost = boxm([-5.0, -10.0, 5.0], [25.0, -5.0, 15.0]);
    let scene = Scene::new("o").with(Item::new("Model", &model)).with(Item::scan("Scan", &scan)).with(Item::new("Ghost", &ghost).opacity(0.5));
    let out = render(&scene, &bare(800, 400, What::View(View::Front))).unwrap();
    let cam = out.panels[0].camera;
    let px = |p: [f64; 3]| {
        let q = cam.world_to_px(p).unwrap();
        out.image.pixel(q[0] as u32, q[1] as u32)
    };
    let m = px([10.0, 0.0, 2.0]);
    let s = px([40.0, 0.0, 10.0]);
    assert!(m[2] as i32 - m[0] as i32 > 60, "model should be strongly coloured: {m:?}");
    assert!((s[0] as i32 - s[2] as i32).abs() < 12 && s[0] > 120, "scan should be light grey: {s:?}");
    // The half-transparent bar in front of the model mixes with it.
    let g = px([10.0, 0.0, 10.0]);
    assert!(g != m && g[0] > m[0] && g[2] < m[2].saturating_add(5), "blend {g:?} over {m:?}");
}

#[test]
fn markers_are_drawn_on_top_with_their_label() {
    let cube = boxm([0.0; 3], [40.0, 40.0, 40.0]);
    let scene = Scene::new("m").with(Item::new("Cube", &cube));
    let plain = render(&scene, &RenderSpec::sized(900, 700).what(What::View(View::Iso))).unwrap();
    // The point is buried inside the cube; it must still show.
    let marked = scene.clone().mark(Marker::point("gap 0.1 < 0.2", [20.0, 20.0, 20.0]));
    let out = render(&marked, &RenderSpec::sized(900, 700).what(What::View(View::Iso))).unwrap();
    let c = out.panels[0].camera.world_to_px([20.0, 20.0, 20.0]).unwrap();
    assert_eq!(out.image.pixel(c[0] as u32, c[1] as u32), [0xd4, 0x00, 0xb0, 255]);
    let changed = (0..out.image.data.len() / 4).filter(|i| out.image.data[i * 4..i * 4 + 3] != plain.image.data[i * 4..i * 4 + 3]).count();
    assert!(changed > 800, "label and leader should change many pixels, got {changed}");
}

#[test]
fn text_is_crisp_and_the_font_covers_ascii() {
    let mut seen = std::collections::HashMap::new();
    for c in (33u8..127).map(char::from) {
        let g = font::glyph(c);
        assert!(g.iter().any(|r| *r != 0), "glyph {c:?} is blank");
        assert!(g.iter().all(|r| *r < 32), "glyph {c:?} is wider than 5 columns");
        if let Some(other) = seen.insert(g, c) {
            panic!("glyphs {c:?} and {other:?} are identical");
        }
    }
    // Scale 2 doubles every pixel exactly; nothing is blurred.
    let cube = boxm([0.0; 3], [1.0; 3]);
    let scene = Scene::new("I").with(Item::new("x", &cube));
    let out = render(&scene, &RenderSpec::default()).unwrap();
    let mut colours = std::collections::HashSet::new();
    // Title is at scale 3 from (8, 8): 'I' is a 3-wide top bar, a stem and a bottom bar.
    for y in 8..8 + 21 {
        for x in 8..8 + 15 {
            colours.insert(out.image.pixel(x, y));
        }
    }
    assert_eq!(colours.len(), 2, "text must be two-tone (ink and paper)");
    assert_eq!(font::text_width("80 x 50 x 32 mm", 2), (15 * 6 - 1) * 2);
}

#[test]
fn views_cuts_and_errors_parse() {
    assert_eq!(View::parse("Top").unwrap(), View::Top);
    assert_eq!(View::parse("30,20").unwrap(), View::AzEl { az: 30.0, el: 20.0 });
    assert!(View::parse("sideways").unwrap_err().contains("top, bottom"));
    assert_eq!(parse_cut("z=28").unwrap(), (Axis::Z, vec![28.0]));
    let (a, v) = parse_cut("z=0:5:80").unwrap();
    assert_eq!((a, v.len(), v[0], v[16]), (Axis::Z, 17, 0.0, 80.0));
    assert_eq!(parse_cut("x=1:0.1:1.3").unwrap().1.len(), 4);
    assert!(parse_cut("w=3").is_err() && parse_cut("z=0:0:5").is_err() && parse_cut("z=5:1:0").is_err());
    let empty = Mesh::default();
    let scene = Scene::new("e").with(Item::new("nothing", &empty));
    assert_eq!(render(&scene, &RenderSpec::default()).unwrap_err(), RenderError::Empty);
    let bad = mesh(vec![[0.0; 3]], vec![[0, 1, 2]]);
    let scene = Scene::new("e").with(Item::new("broken", &bad));
    assert!(render(&scene, &RenderSpec::default()).unwrap_err().to_string().contains("broken"));
    let cube = boxm([0.0; 3], [1.0; 3]);
    let scene = Scene::new("e").with(Item::new("c", &cube));
    assert!(matches!(render(&scene, &RenderSpec::sized(10, 10)), Err(RenderError::BadSpec(_))));
    assert!(matches!(render(&scene, &RenderSpec::default().what(What::DiffMap { a: 0, b: 0, range: None, view: None })), Err(RenderError::BadSpec(_))));
}

#[test]
fn every_named_view_looks_from_the_right_side() {
    // A cube with a small marker box on its +X, -Y and +Z faces.
    let cube = boxm([0.0; 3], [20.0; 3]);
    let px = boxm([20.0, 8.0, 8.0], [24.0, 12.0, 12.0]);
    let scene = Scene::new("v").with(Item::new("Cube", &cube).color([200, 200, 200])).with(Item::new("PlusX", &px).color([255, 0, 0]));
    let red = |img: &Image| (0..img.width * img.height).filter(|i| {
        let p = img.pixel(i % img.width, i / img.width);
        p[0] > 150 && p[1] < 60 && p[2] < 60
    }).count();
    let n = |v: View| red(&render(&scene, &bare(300, 300, What::View(v))).unwrap().image);
    assert!(n(View::Right) > 300, "the +X feature faces the right view");
    assert_eq!(n(View::Left), 0, "and is hidden from the left");
    // In the front view it sticks out to the right; in the back view to the left.
    let side = |v: View| {
        let out = render(&scene, &bare(300, 300, What::View(v))).unwrap();
        let c = out.panels[0].camera;
        (c.world_to_px([24.0, 10.0, 10.0]).unwrap()[0] - c.world_to_px([0.0, 10.0, 10.0]).unwrap()[0]).signum()
    };
    assert_eq!((side(View::Front), side(View::Back), side(View::Top), side(View::Bottom)), (1.0, -1.0, 1.0, 1.0));
    // Z is up on screen in the side views, Y is up in the top view.
    let c = render(&scene, &bare(300, 300, What::View(View::Top))).unwrap().panels[0].camera;
    assert!(c.world_to_px([0.0, 20.0, 0.0]).unwrap()[1] < c.world_to_px([0.0, 0.0, 0.0]).unwrap()[1]);
    let c = render(&scene, &bare(300, 300, What::View(View::Right))).unwrap().panels[0].camera;
    assert!(c.world_to_px([0.0, 0.0, 20.0]).unwrap()[1] < c.world_to_px([0.0, 0.0, 0.0]).unwrap()[1]);
    assert!(c.world_to_px([0.0, 20.0, 0.0]).unwrap()[0] > c.world_to_px([0.0, 0.0, 0.0]).unwrap()[0]);
}

#[test]
fn a_closed_box_given_as_a_scan_keeps_flat_faces_and_crisp_edges() {
    // Welded corners are shared by three faces; averaging normals there smears every face.
    let cube = boxm([0.0, 0.0, 0.0], [30.0, 20.0, 25.0]);
    let scene = Scene::new("scan").with(Item::scan("box.stl", &cube));
    let spec = RenderSpec { depth_cue: false, ..bare(500, 500, What::View(View::AzEl { az: 30.0, el: 20.0 })) };
    let out = render(&scene, &spec).unwrap();
    let cam = out.panels[0].camera;
    // each visible face: one shade everywhere, from near a corner to the middle
    for (centre, u, v) in [([15.0, 0.0, 12.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]), ([30.0, 10.0, 12.5], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]), ([15.0, 10.0, 25.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])] {
        let at = |a: f64, b: f64| {
            let p = [0, 1, 2].map(|k| centre[k] + a * u[k] + b * v[k]);
            let px = cam.world_to_px(p).unwrap();
            out.image.pixel(px[0].round() as u32, px[1].round() as u32)
        };
        let mid = at(0.0, 0.0);
        for (a, b) in [(-8.0, -8.0), (8.0, 8.0), (-8.0, 8.0), (8.0, -8.0), (5.0, 0.0)] {
            assert_eq!(at(a, b), mid, "face around {centre:?} is shaded unevenly at ({a}, {b})");
        }
    }
    // and the three faces differ from each other
    let shade = |p: [f64; 3]| {
        let px = cam.world_to_px(p).unwrap();
        lum(out.image.pixel(px[0].round() as u32, px[1].round() as u32))
    };
    let (front, right, top) = (shade([15.0, 0.0, 12.5]), shade([30.0, 10.0, 12.5]), shade([15.0, 10.0, 25.0]));
    assert!((front - right).abs() > 8.0 && (top - right).abs() > 8.0 && (front - top).abs() > 3.0, "faces {front} {right} {top}");
}

#[test]
fn recesses_are_darkened_seen_straight_on_and_ridges_are_not() {
    // A tray: 5 mm rim around a floor 8 mm lower, seen from the top.
    let tray = open_box([40.0, 40.0, 10.0], 5.0);
    let (lo, hi) = tray.bounds().unwrap();
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let scene = Scene::new("tray").with(Item::new("Tray", &tray));
    let shot = |cue: bool| render(&scene, &RenderSpec { depth_cue: cue, ..bare(400, 400, What::View(View::Top)) }).unwrap();
    let (with, without) = (shot(true), shot(false));
    let cam = with.panels[0].camera;
    let at = |img: &Image, x: f64, y: f64| {
        let px = cam.world_to_px([x, y, hi[2]]).unwrap();
        lum(img.pixel(px[0].round() as u32, px[1].round() as u32))
    };
    let inner = lo[0] + 5.0;
    // without the cue the floor is one shade, the same as the rim: nothing says which is lower
    assert_eq!(at(&without.image, inner + 0.4, c[1]), at(&without.image, c[0], c[1]));
    assert_eq!(at(&without.image, c[0], c[1]), at(&without.image, lo[0] + 2.5, c[1]));
    // with it the floor darkens towards the wall it lies below
    let (near, mid) = (at(&with.image, inner + 0.4, c[1]), at(&with.image, c[0], c[1]));
    assert!(near < mid - 8.0, "floor beside the wall {near}, floor centre {mid}");
    // restrained: never more than a third darker
    assert!(near > mid * 0.6, "floor beside the wall {near}, floor centre {mid}");
    // far from any wall nothing changes, and the rim (a ridge) is untouched up to its edge
    assert_eq!(mid, at(&without.image, c[0], c[1]));
    assert_eq!(at(&with.image, inner - 0.4, c[1]), at(&with.image, lo[0] + 2.5, c[1]));
    assert_eq!(at(&with.image, lo[0] + 2.5, c[1]), at(&without.image, lo[0] + 2.5, c[1]));
}

#[test]
fn groups_get_one_panel_each_at_one_scale() {
    let base = boxm([0.0, 0.0, 0.0], [40.0, 30.0, 10.0]);
    let shut = boxm([0.0, 0.0, 10.0], [40.0, 30.0, 12.0]);
    let open = boxm([0.0, 28.0, 10.0], [40.0, 30.0, 50.0]);
    let (blue, orange) = (PALETTE[0], PALETTE[1]);
    let scene = Scene::new("lid")
        .with(Item::new("Base", &base).color(blue))
        .with(Item::new("Lid", &shut).color(orange))
        .with(Item::new("Base", &base).color(blue))
        .with(Item::new("Lid", &open).color(orange));
    let groups = vec![Group { title: "CLOSED".into(), items: vec![0, 1] }, Group { title: "OPEN".into(), items: vec![2, 3] }];
    let spec = RenderSpec::sized(1200, 700).what(What::Groups { groups: groups.clone(), view: Some(View::Front), cut: None });
    let out = render(&scene, &spec).unwrap();
    assert_eq!(out.panels.len(), 2);
    assert_eq!(out.panels[0].group.as_deref(), Some("CLOSED"));
    assert!(out.panels[1].title.starts_with("OPEN: FRONT"), "{}", out.panels[1].title);
    assert_eq!(out.panels[0].camera.scale, out.panels[1].camera.scale);
    assert_eq!(out.panels[0].camera.center, out.panels[1].camera.center);
    // each panel shows its own lid: a point 40 mm up is lid only when open
    let colour = |panel: usize, p: [f64; 3]| {
        let px = out.panels[panel].camera.world_to_px(p).unwrap();
        out.image.pixel(px[0].round() as u32, px[1].round() as u32)
    };
    assert!(is_white(colour(0, [20.0, 0.0, 40.0])), "{:?}", colour(0, [20.0, 0.0, 40.0]));
    assert!(colour(1, [20.0, 0.0, 40.0])[0] > 180 && colour(1, [20.0, 0.0, 40.0])[2] < 90, "{:?}", colour(1, [20.0, 0.0, 40.0]));
    assert!(colour(0, [20.0, 0.0, 5.0])[2] > 150 && colour(1, [20.0, 0.0, 5.0])[2] > 150);

    // with a cut and no view: a section drawing of each group's own items
    let spec = RenderSpec::sized(1200, 700).what(What::Groups { groups, view: None, cut: Some((Axis::X, 20.0)) });
    let out = render(&scene, &spec).unwrap();
    assert_eq!(out.panels.iter().map(|p| p.kind).collect::<Vec<_>>(), [PanelKind::Section { axis: Axis::X, value: 20.0 }; 2]);
    let ink = |panel: usize, p: [f64; 3]| {
        let px = out.panels[panel].camera.world_to_px(p).unwrap();
        !is_white(out.image.pixel(px[0].round() as u32, px[1].round() as u32))
    };
    assert!(!ink(0, [20.0, 29.0, 37.0]) && ink(1, [20.0, 29.0, 37.0]));
    assert!(ink(0, [20.0, 13.0, 11.3]) && !ink(1, [20.0, 13.0, 11.3]));
    // an index that does not exist is refused
    let bad = RenderSpec::default().what(What::Groups { groups: vec![Group { title: "X".into(), items: vec![9] }], view: None, cut: None });
    assert!(matches!(render(&scene, &bad), Err(RenderError::BadSpec(_))));
}
