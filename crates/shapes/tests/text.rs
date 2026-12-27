mod common;
use common::*;
use reopenscad_shapes::*;
use std::time::Instant;

const BOLD: &str = "Liberation Sans:style=Bold";

#[track_caller]
fn ok(s: &Shape2D) -> f64 {
    s.validate().unwrap_or_else(|e| panic!("invalid: {e}"));
    if !s.is_empty() {
        let t = triangulate(s).unwrap_or_else(|e| panic!("triangulate: {e}"));
        check_triangulation(s, &t).unwrap_or_else(|e| panic!("triangulation: {e}"));
    }
    s.area()
}

fn outers_holes(s: &Shape2D) -> (usize, usize) {
    let o = s.contours().iter().filter(|c| reopenscad_shapes::shape2d::contour_is_ccw(c)).count();
    (o, s.contours().len() - o)
}

#[test]
fn metrics_and_size() {
    let f = Fonts::bundled_only();
    // Liberation Sans: 2048 units per em, "A" advances 1366, a capital is 1409 tall
    let em = 10.0 / 0.72;
    let m = textmetrics(&TextParams::new("A"), &f).unwrap();
    close(m.advance[0], 1366.0 / 2048.0 * em, 1e-12);
    assert_eq!(m.advance[1], 0.0);
    let m = textmetrics(&TextParams::new("H"), &f).unwrap();
    close(m.ascent, 1409.0 / 2048.0 * em, 1e-12);
    assert_eq!(m.descent, 0.0);
    close(m.size[1], 1409.0 / 2048.0 * em, 1e-12);
    assert_eq!(m.offset, [0.0, 0.0]);
    let m = textmetrics(&TextParams::new("Hg"), &f).unwrap();
    assert!(m.descent < -1.0 && m.ascent > 9.0);
    close(m.size[1], m.ascent - m.descent, 1e-12);
    assert_eq!(m.position[1], m.descent);
    // size scales everything
    let m2 = textmetrics(&TextParams::new("Hg").size(25.0), &f).unwrap();
    close(m2.ascent, m.ascent * 2.5, 1e-12);
    close(m2.advance[0], m.advance[0] * 2.5, 1e-12);
    // kerning: "AV" is tighter than A + V
    let (a, v, av) = (
        textmetrics(&TextParams::new("A"), &f).unwrap().advance[0],
        textmetrics(&TextParams::new("V"), &f).unwrap().advance[0],
        textmetrics(&TextParams::new("AV"), &f).unwrap().advance[0],
    );
    assert!(av < a + v - 0.3, "{av} vs {}", a + v);
    // the shape agrees with the metrics
    let t = Tess::default();
    let s = text(&TextParams::new("Hg"), &f, &t).unwrap();
    let b = s.bounds().unwrap();
    assert!((b[0][1] - m.descent).abs() < 0.02 && (b[1][1] - m.ascent).abs() < 0.02, "{b:?} {m:?}");
    assert!((b[0][0] - m.position[0]).abs() < 0.02 && (b[1][0] - b[0][0] - m.size[0]).abs() < 0.03);
    // empty string and spaces: an empty shape, but an advance
    assert!(text(&TextParams::new(""), &f, &t).unwrap().is_empty());
    assert!(text(&TextParams::new("   "), &f, &t).unwrap().is_empty());
    assert!(textmetrics(&TextParams::new("   "), &f).unwrap().advance[0] > 5.0);
}

#[test]
fn glyph_topology() {
    let f = Fonts::bundled_only();
    let t = Tess::default();
    for (s, want) in [("I", (1, 0)), ("i", (2, 0)), ("o", (1, 1)), ("B", (1, 2)), ("8", (1, 2)), ("%", (3, 2)), ("Toxic,", (7, 1)), ("\u{c4}", (3, 1)), ("\u{416}", (1, 0))] {
        for font in [DEFAULT_FONT, BOLD, "Liberation Sans:style=Italic"] {
            let sh = text(&TextParams::new(s).font(font), &f, &t).unwrap();
            ok(&sh);
            assert_eq!(outers_holes(&sh), want, "{s:?} in {font}");
        }
    }
    // every printable ASCII character and a run of Latin-1, Greek and Cyrillic, one by one and together
    let mut all = String::new();
    for ch in (0x21u32..0x7f).chain(0xa1..0x180).chain(0x391..0x3ca).chain(0x410..0x450) {
        let Some(c) = char::from_u32(ch) else { continue };
        if ch == 0x3a2 || ch == 0xad {
            continue;
        }
        let sh = text(&TextParams::new(&c.to_string()).font(BOLD), &f, &t).unwrap_or_else(|e| panic!("{c:?}: {e}"));
        assert!(ok(&sh) > 0.0, "{c:?}");
        all.push(c);
    }
    let started = Instant::now();
    let sh = text(&TextParams::new(&all).font(BOLD).size(11.0), &f, &t).unwrap();
    let took = started.elapsed();
    ok(&sh);
    println!("{} characters at size 11, default $fe: {} points, {} contours, {took:?}", all.chars().count(), sh.point_count(), sh.contours().len());
}

#[test]
fn alignment_spacing_direction() {
    let f = Fonts::bundled_only();
    let t = Tess::default();
    let base = TextParams::new("WIDE").font(BOLD);
    let adv = textmetrics(&base, &f).unwrap().advance[0];
    let left = text(&base, &f, &t).unwrap().bounds().unwrap();
    let centre = text(&base.clone().halign(HAlign::Center), &f, &t).unwrap().bounds().unwrap();
    let right = text(&base.clone().halign(HAlign::Right), &f, &t).unwrap().bounds().unwrap();
    close(centre[0][0], left[0][0] - adv / 2.0, 1e-9);
    close(right[0][0], left[0][0] - adv, 1e-9);
    assert!(right[1][0] <= 0.0 && left[0][0] >= 0.0);
    let hg = TextParams::new("Hg");
    let top = text(&hg.clone().valign(VAlign::Top), &f, &t).unwrap().bounds().unwrap();
    let bottom = text(&hg.clone().valign(VAlign::Bottom), &f, &t).unwrap().bounds().unwrap();
    let mid = text(&hg.clone().valign(VAlign::Center), &f, &t).unwrap().bounds().unwrap();
    assert!(top[1][1].abs() < 0.02 && bottom[0][1].abs() < 0.02 && (mid[0][1] + mid[1][1]).abs() < 0.04);
    let m = textmetrics(&hg.clone().valign(VAlign::Top), &f).unwrap();
    close(m.ascent + 1.0, 1.0, 1e-12);
    // spacing opens the gaps and leaves the letters alone
    let tight = text(&TextParams::new("MMMM"), &f, &t).unwrap();
    let loose = text(&TextParams::new("MMMM").spacing(2.0), &f, &t).unwrap();
    close(loose.area(), tight.area(), 1e-9);
    let (bt, bl) = (tight.bounds().unwrap(), loose.bounds().unwrap());
    assert!(bl[1][0] - bl[0][0] > 1.7 * (bt[1][0] - bt[0][0]));
    close(bl[1][1], bt[1][1], 1e-12);
    // right to left: same letters, first one rightmost, ending at the origin
    let ltr = text(&TextParams::new("abc"), &f, &t).unwrap();
    let rtl = text(&TextParams::new("abc").direction(Direction::Rtl), &f, &t).unwrap();
    close(rtl.area(), ltr.area(), 1e-9);
    // halign = left still puts the left edge of the line at the origin
    let (bl2, br2) = (ltr.bounds().unwrap(), rtl.bounds().unwrap());
    assert!(br2[0][0] > -0.5 && (br2[1][0] - br2[0][0] - (bl2[1][0] - bl2[0][0])).abs() < 0.5, "{br2:?} {bl2:?}");
    let dot_x = |s: &Shape2D| {
        let c = s.contours().iter().min_by(|a, b| a.len().cmp(&b.len())).unwrap();
        c[0][0]
    };
    let l_dot = text(&TextParams::new("W."), &f, &t).unwrap();
    let r_dot = text(&TextParams::new("W.").direction(Direction::Rtl), &f, &t).unwrap();
    assert!(dot_x(&l_dot) > 9.0 && dot_x(&r_dot) < 3.0, "{} {}", dot_x(&l_dot), dot_x(&r_dot));
    assert!(textmetrics(&TextParams::new("abc").direction(Direction::Rtl), &f).unwrap().advance[0] < 0.0);
    // top to bottom: a column
    let col = text(&TextParams::new("abc").direction(Direction::Ttb), &f, &t).unwrap();
    ok(&col);
    let b = col.bounds().unwrap();
    assert!(b[1][1] <= 0.0 && b[1][1] - b[0][1] > 25.0 && b[1][0] - b[0][0] < 9.0 && b[0][0] < 0.0 && b[1][0] > 0.0);
    let up = text(&TextParams::new("abc").direction(Direction::Btt), &f, &t).unwrap();
    assert!(up.bounds().unwrap()[0][1] >= 0.0);
    assert_eq!(HAlign::parse("center").unwrap(), HAlign::Center);
    assert!(HAlign::parse("middle").unwrap_err().message.contains("unknown halign"));
    assert!(VAlign::parse("baseline").is_ok() && VAlign::parse("x").is_err());
    assert!(Direction::parse("ttb").is_ok() && Direction::parse("down").is_err());
}

#[test]
fn smoothness_follows_fe() {
    let f = Fonts::bundled_only();
    let p = TextParams::new("Sog8").font(BOLD).size(11.0);
    let coarse = text(&p, &f, &Tess::with_fe(0.2)).unwrap();
    let default = text(&p, &f, &Tess::default()).unwrap();
    let fine = text(&p, &f, &Tess::with_fe(0.001)).unwrap();
    for s in [&coarse, &default, &fine] {
        ok(s);
    }
    assert!(coarse.point_count() < default.point_count() && default.point_count() < fine.point_count());
    // the area converges; the default is within a hair of the fine one
    assert!((default.area() - fine.area()).abs() < 0.005 * fine.area(), "{} {}", default.area(), fine.area());
    assert!((coarse.area() - fine.area()).abs() > (default.area() - fine.area()).abs());
    // smooth at the default: no curve facet turns more than a few degrees... measured on the "o"
    let o = text(&TextParams::new("o").font(BOLD).size(11.0), &f, &Tess::default()).unwrap();
    assert!(o.point_count() >= 60, "{}", o.point_count());
    // $fn: that many facets per curve piece, as in OpenSCAD
    let f1 = text(&p, &f, &Tess::with_fn(1)).unwrap();
    let f8 = text(&p, &f, &Tess::with_fn(8)).unwrap();
    ok(&f1);
    ok(&f8);
    assert!(f1.point_count() < f8.point_count());
    // deterministic
    assert_eq!(text(&p, &f, &Tess::default()).unwrap(), default);
}

#[test]
fn failures_name_the_problem() {
    let f = Fonts::bundled_only();
    let t = Tess::default();
    let e = text(&TextParams::new("A").font("No Such Font"), &f, &t).unwrap_err();
    assert!(e.message.contains("\"No Such Font\" is not installed"), "{e}");
    let e = text(&TextParams::new("A").font("Liberation Sanz"), &f, &t).unwrap_err();
    assert!(e.message.contains("Similar names: Liberation Sans"), "{e}");
    let e = text(&TextParams::new("A").font("Liberation Sans:style=Black"), &f, &t).unwrap_err();
    assert!(e.message.contains("no style \"Black\"") && e.message.contains("Regular, Bold, Italic"), "{e}");
    let e = text(&TextParams::new("ok \u{4e2d}").font(BOLD), &f, &t).unwrap_err();
    assert!(e.message.contains("no glyph for \"\u{4e2d}\" (U+4E2D)") && e.message.contains(BOLD), "{e}");
    let e = text(&TextParams::new("two\nlines"), &f, &t).unwrap_err();
    assert!(e.message.contains("line break"), "{e}");
    assert!(text(&TextParams::new("A").size(0.0), &f, &t).is_err());
    assert!(text(&TextParams::new("A").size(f64::NAN), &f, &t).is_err());
    assert!(text(&TextParams::new("A").spacing(0.0), &f, &t).is_err());
    assert!(text(&TextParams::new("A").font(":style=Bold"), &f, &t).is_err());
    assert!(text(&TextParams::new("A").font("Liberation Sans:bold"), &f, &t).unwrap_err().message.contains("Family:style=Bold"));
    assert_eq!(parse_font_spec("Liberation Sans:style=Bold Italic").unwrap(), ("Liberation Sans".to_string(), Some("Bold Italic".to_string())));
    // names are matched without regard to case and spaces
    let a = text(&TextParams::new("A").font("liberation sans:style=bold"), &f, &t).unwrap();
    assert_eq!(a, text(&TextParams::new("A").font(BOLD), &f, &t).unwrap());
    assert_eq!(text(&TextParams::new("A").font("Liberation Sans:style=Regular"), &f, &t).unwrap(), text(&TextParams::new("A"), &f, &t).unwrap());
}

#[test]
fn system_fonts() {
    let started = Instant::now();
    let f = Fonts::new();
    let families = f.families();
    println!("{} font families found in {:?}", families.len(), started.elapsed());
    let t = Tess::default();
    let (mut good, mut cff, mut other) = (0, 0, 0);
    let started = Instant::now();
    for fam in &families {
        // every installed family: either a valid shape or a clear reason
        match text(&TextParams::new("Rag 8").font(fam), &f, &t) {
            Ok(s) => {
                ok(&s);
                good += 1;
            }
            Err(e) if e.message.contains("PostScript") => {
                if std::env::var("FONT_DEBUG").is_ok() {
                    println!("{fam}: {e}");
                }
                cff += 1
            }
            Err(e) => {
                if std::env::var("FONT_DEBUG").is_ok() {
                    println!("{fam}: {e}");
                }
                assert!(
                    e.message.contains("no glyph") || e.message.contains("no style") || e.message.contains("damaged"),
                    "{fam}: {e}"
                );
                other += 1;
            }
        }
    }
    println!("\"Rag 8\" in every family: {good} built, {cff} refused as PostScript outlines, {other} lack the letters or a regular style; {:?}", started.elapsed());
    assert!(good >= 1);
}

/// Every text call of tests/fixtures/engraving at its real size.
#[test]
fn engraving_fixture_texts() {
    let f = Fonts::bundled_only();
    let lines = [("Toxic,", 11.0), ("3d printing", 11.0), ("resin liquid.", 11.0), ("DO NOT TILT OR OPEN", 13.0)];
    let h = 1.8; // label_depth + 1
    for (label, tess) in [("default $fe", Tess::default()), ("$fn = 8 as in the fixtures", Tess::with_fn(8))] {
        let mut total = std::time::Duration::ZERO;
        for scale in [1.0, 1.2] {
            for (s, size) in lines {
                let p = TextParams::new(s).size(size).font(BOLD).halign(HAlign::Center);
                let t0 = Instant::now();
                let shape = text(&p, &f, &tess).unwrap();
                let t1 = Instant::now();
                let shape = if scale != 1.0 { shape.scaled([scale, scale]).unwrap() } else { shape };
                // "every text offset set to zero"
                let same = offset(&shape, 0.0, Join::Round, &tess).unwrap();
                assert_eq!(same, shape);
                let t2 = Instant::now();
                let m = linear_extrude(&shape, &LinearExtrudeParams::new(h), &tess, 7).unwrap();
                let t3 = Instant::now();
                m.validate().unwrap_or_else(|e| panic!("{s:?}: {e:?}"));
                let st = check_mesh(&m, 7).unwrap_or_else(|e| panic!("{s:?}: {e}"));
                close(st.volume, shape.area() * h, 1e-9);
                ok(&shape);
                total += t3 - t0;
                println!(
                    "{label}: {s:?} size {size} x{scale}: {} points, {} triangles; text {:?}, offset(0) {:?}, linear_extrude {:?}",
                    shape.point_count(),
                    m.tris.len(),
                    t1 - t0,
                    t2 - t1,
                    t3 - t2
                );
            }
        }
        println!("{label}: all 8 labels in {total:?}");
        assert!(total.as_millis() < 500);
    }
}

#[test]
fn text_offsets_and_chamfers() {
    let f = Fonts::bundled_only();
    let t = Tess::default();
    let shape = text(&TextParams::new("resin liquid.").size(11.0).font(BOLD).halign(HAlign::Center), &f, &t).unwrap();
    let area = ok(&shape);
    // offsets of lettering: fatten, thin, round
    let t0 = Instant::now();
    let fat = offset(&shape, 0.3, Join::Round, &t).unwrap();
    let thin = offset(&shape, -0.3, Join::Round, &t).unwrap();
    let delta = offset(&shape, 0.3, Join::Miter, &t).unwrap();
    let gone = offset(&shape, -2.0, Join::Round, &t).unwrap();
    println!("three offsets of {} points: {:?}", shape.point_count(), t0.elapsed());
    assert!(ok(&fat) > area && ok(&thin) < area && ok(&delta) > fat.area());
    assert!(gone.is_empty());
    let outline = band(&shape, 0.0, 0.25, &t).unwrap();
    assert!(ok(&outline) > 0.0);
    // small lettering with a top chamfer: strokes are about 0.9 mm wide at size 5
    let small = text(&TextParams::new("Toxic 38").size(5.0).font(BOLD), &f, &t).unwrap();
    for (what, p) in [
        ("chamfer 0.2", LinearExtrudeParams::new(1.0).chamfer(0.0, 0.2)),
        ("chamfer 0.6, wider than the strokes", LinearExtrudeParams::new(1.0).chamfer(0.0, 0.6)),
        ("fillet 0.3", LinearExtrudeParams::new(1.0).fillet(0.0, 0.3)),
        ("bottom chamfer 0.3", LinearExtrudeParams::new(1.0).chamfer(0.3, 0.0)),
        ("flared foot", LinearExtrudeParams::new(1.0).chamfer(-0.2, 0.0)),
    ] {
        let t0 = Instant::now();
        let m = linear_extrude(&small, &p, &t, 7).unwrap_or_else(|e| panic!("{what}: {e}"));
        let took = t0.elapsed();
        m.validate().unwrap_or_else(|e| panic!("{what}: {e:?}"));
        let v = m.volume();
        let full = small.area();
        println!("size 5 text, {what}: {} triangles, volume {:.3} of {:.3}, {took:?}", m.tris.len(), v, full);
        if what == "flared foot" {
            assert!(v > full);
        } else {
            assert!(v < full && v > full * 0.5);
        }
    }
    // union of text with a plate outline, as engraving does in 2D
    let plate = square(&SquareParams::new([90.0, 16.0]).center(true), &t).unwrap();
    let cut = difference(&plate, &shape.translated([0.0, -4.0]).unwrap()).unwrap();
    close(ok(&cut), plate.area() - area, 1e-9);
}

/// Every glyph of every installed font with PostScript outlines must
/// decode. With `CFF_DUMP=<file>` the area of each glyph is written out for
/// comparison with another reader.
#[test]
fn postscript_outlines_everywhere() {
    use reopenscad_shapes::font::cff::Seg;
    use reopenscad_shapes::font::truetype::{face_count, Face};
    use std::io::Write;
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    let mut dirs: Vec<std::path::PathBuf> = vec!["/System/Library/Fonts".into(), "/Library/Fonts".into(), "/usr/share/fonts".into()];
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(format!("{home}/Library/Fonts").into());
    }
    while let Some(d) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if matches!(p.extension().and_then(|x| x.to_str()), Some("otf" | "ttc" | "ttf" | "otc")) {
                files.push(p);
            }
        }
    }
    files.sort();
    let mut dump = std::env::var("CFF_DUMP").ok().map(|p| std::io::BufWriter::new(std::fs::File::create(p).unwrap()));
    let (mut faces, mut glyphs, mut curves, mut bad) = (0, 0usize, 0usize, 0usize);
    let started = Instant::now();
    for path in &files {
        let Ok(bytes) = std::fs::read(path) else { continue };
        let data: std::sync::Arc<[u8]> = bytes.into();
        for index in 0..face_count(&data) {
            let Ok(face) = Face::parse(data.clone(), index) else { continue };
            if !face.has_cubic_outlines() {
                continue;
            }
            faces += 1;
            for g in 0..face.glyph_count() {
                let Some(contours) = face.cubic_outline(g) else {
                    bad += 1;
                    continue;
                };
                glyphs += 1;
                // exact area under lines and cubic curves
                let cr = |p: [f64; 2], q: [f64; 2]| p[0] * q[1] - q[0] * p[1];
                let mut area = 0.0;
                for c in &contours {
                    let mut cur = c.start;
                    for s in &c.segs {
                        match *s {
                            Seg::Line(p) => {
                                area += 0.5 * cr(cur, p);
                                cur = p;
                            }
                            Seg::Cubic(a, b, p) => {
                                curves += 1;
                                area += (6.0 * cr(cur, a) + 3.0 * cr(cur, b) + cr(cur, p) + 3.0 * cr(a, b) + 3.0 * cr(a, p) + 6.0 * cr(b, p)) / 20.0;
                                cur = p;
                            }
                        }
                    }
                    area += 0.5 * cr(cur, c.start);
                }
                if let Some(w) = dump.as_mut() {
                    writeln!(w, "{}\t{index}\t{g}\t{area:.3}\t{}", path.display(), contours.len()).unwrap();
                }
            }
        }
    }
    println!("PostScript outlines: {faces} faces, {glyphs} glyphs, {curves} curves decoded in {:?}; {bad} glyphs failed", started.elapsed());
    assert_eq!(bad, 0);
}

/// Installed families with PostScript outlines, in whatever style and
/// script they have: text comes out as a valid shape.
#[test]
fn postscript_families() {
    let f = Fonts::new();
    let t = Tess::default();
    let (mut families, mut built, mut points) = (0, 0, 0usize);
    let mut time = std::time::Duration::ZERO;
    let mut unbuilt: Vec<String> = Vec::new();
    for fam in f.families() {
        // a style the family has
        let face = match f.face(&fam, None) {
            Ok(face) => Some((face, None)),
            Err(e) => e.message.split("it has: ").nth(1).and_then(|l| {
                let style = l.split(", ").next()?.to_string();
                Some((f.face(&fam, Some(&style)).ok()?, Some(style)))
            }),
        };
        let Some((face, style)) = face else { continue };
        if !face.has_cubic_outlines() {
            continue;
        }
        families += 1;
        let spec = match &style {
            Some(s) => format!("{fam}:style={s}"),
            None => fam.clone(),
        };
        let mut done = false;
        for sample in ["Rag 8&", "0123", "한글 조각", "漢字の彫刻", "อักษร", "नमस्ते", "+-"] {
            if !sample.chars().all(|c| c == ' ' || face.glyph_index(c).is_some()) {
                continue;
            }
            let started = Instant::now();
            let s = text(&TextParams::new(sample).font(&spec), &f, &t).unwrap_or_else(|e| panic!("{spec}: {e}"));
            time += started.elapsed();
            if s.is_empty() {
                continue;
            }
            ok(&s);
            let m = textmetrics(&TextParams::new(sample).font(&spec), &f).unwrap();
            let b = s.bounds().unwrap();
            assert!((b[1][0] - b[0][0] - m.size[0]).abs() < 0.05 && (b[1][1] - b[0][1] - m.size[1]).abs() < 0.05, "{spec}: {b:?} {:?}", m.size);
            points += s.point_count();
            built += 1;
            done = true;
            break;
        }
        if !done {
            unbuilt.push(fam);
        }
    }
    println!("families with PostScript outlines: {families}; text built in {built} ({points} points, {time:?}); no sample fits: {unbuilt:?}");
    if families > 0 {
        assert!(built > 0);
    }
}
