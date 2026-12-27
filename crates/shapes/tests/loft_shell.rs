mod common;
use common::*;
use reopenscad_shapes::*;
use std::f64::consts::PI;
use std::time::Instant;

fn pts(shape: &Shape2D) -> LoftRing {
    LoftRing::Points(shape.contours()[0].clone())
}
fn rect(w: f64, h: f64) -> Vec<[f64; 2]> {
    vec![[-w / 2.0, -h / 2.0], [w / 2.0, -h / 2.0], [w / 2.0, h / 2.0], [-w / 2.0, h / 2.0]]
}
/// The README example.
fn side(scale: f64, r: f64, tess: &Tess) -> ResolvedOutline {
    let s = |p: [f64; 2]| [p[0] * scale, p[1] * scale];
    Outline::new(
        vec![
            OutlineItem::Point(s([0.0, 0.0])),
            OutlineItem::Corner { p: s([80.0, 0.0]), treat: if r > 0.0 { Corner::Round(r) } else { Corner::Sharp } },
            OutlineItem::Corner { p: s([80.0, 30.0]), treat: Corner::Chamfer(2.0) },
            OutlineItem::Arc { through: s([40.0, 42.0]), to: s([0.0, 30.0]) },
        ],
        true,
    )
    .resolve(tess)
    .unwrap()
}

#[test]
fn lofts() {
    let t = Tess::default();
    // equal sections: a prism, exactly
    let a = LoftRing::Points(rect(10.0, 6.0));
    let m = loft(&[LoftSection::at_z(0.0, a.clone()), LoftSection::at_z(7.0, a.clone())], false, &t, 4).unwrap();
    let s = valid(&m, 4);
    assert_eq!((s.volume, s.tris, s.verts), (420.0, 12, 8));
    // listed clockwise, or top down: the same solid
    let cw = LoftRing::Points(rect(10.0, 6.0).into_iter().rev().collect());
    assert_eq!(valid(&loft(&[LoftSection::at_z(0.0, cw.clone()), LoftSection::at_z(7.0, cw.clone())], false, &t, 4).unwrap(), 4).volume, 420.0);
    assert_eq!(valid(&loft(&[LoftSection::at_z(7.0, a.clone()), LoftSection::at_z(0.0, a.clone())], false, &t, 4).unwrap(), 4).volume, 420.0);
    // frustum of a pyramid: h/3 (A1 + A2 + sqrt(A1 A2))
    let b = LoftRing::Points(rect(5.0, 3.0));
    let m = loft(&[LoftSection::at_z(0.0, a.clone()), LoftSection::at_z(9.0, b.clone())], false, &t, 4).unwrap();
    close(valid(&m, 4).volume, 3.0 * (60.0 + 15.0 + 30.0), 1e-12);
    // three sections, ruled and smooth; smooth passes through the middle section exactly
    let secs = [LoftSection::at_z(0.0, a.clone()), LoftSection::at_z(5.0, b.clone()), LoftSection::at_z(12.0, a.clone())];
    let ruled = loft(&secs, false, &t, 4).unwrap();
    close(valid(&ruled, 4).volume, 5.0 / 3.0 * 105.0 + 7.0 / 3.0 * 105.0, 1e-12);
    let smooth = loft(&secs, true, &t, 4).unwrap();
    let s = valid(&smooth, 4);
    assert!(s.tris > ruled.tris.len() * 4);
    for corner in rect(5.0, 3.0) {
        assert!(smooth.verts.contains(&[corner[0], corner[1], 5.0]));
    }
    // the waist is the narrowest place: nothing inside the middle section's outline at other heights... the smooth one is fuller
    assert!(s.volume > ruled.volume() * 0.6 && s.volume < 12.0 * 60.0, "{} {}", s.volume, ruled.volume());
    // smooth through circles of radius following a parabola r(z): compare with the solid of revolution
    let n = 48;
    let circle_at = |z: f64| LoftSection::at_z(z, pts(&circle(5.0 + 0.1 * z * (10.0 - z), &Tess::with_fn(n)).unwrap()));
    let vase = loft(&[circle_at(0.0), circle_at(2.0), circle_at(5.0), circle_at(8.0), circle_at(10.0)], true, &Tess::with_fe(0.002), 4).unwrap();
    // integral of pi r^2 dz for r = 5 + z - z^2/10, z in 0..10
    let exact: f64 = (0..100000).map(|i| { let z = (i as f64 + 0.5) / 10000.0; PI * (5.0 + 0.1 * z * (10.0 - z)).powi(2) / 10000.0 }).sum();
    let v = valid(&vase, 4).volume;
    assert!(v < exact && v > exact * 0.99, "{v} {exact}");
    // tilted section by a frame
    let top = LoftSection::at_frame(Frame::new([0.0, 0.0, 10.0], [0.0, 30.0, 0.0]).unwrap(), a.clone());
    let m = loft(&[LoftSection::at_z(0.0, a.clone()), top], false, &t, 4).unwrap();
    let s = valid(&m, 4);
    assert!((s.max[2] - (10.0 + 5.0 * 0.5)).abs() < 1e-12 && s.volume > 500.0);
    // a section with a hole: a tapered tube
    let ring = |z: f64, r: f64| LoftSection::at_z(z, pts(&circle(r, &Tess::with_fn(32)).unwrap())).hole(pts(&circle(r - 2.0, &Tess::with_fn(32)).unwrap()));
    let m = loft(&[ring(0.0, 10.0), ring(20.0, 6.0)], false, &t, 4).unwrap();
    let k = ngon_area(1.0, 32);
    let frustum = |r1: f64, r2: f64| 20.0 / 3.0 * k * (r1 * r1 + r2 * r2 + r1 * r2);
    close(valid(&m, 4).volume, frustum(10.0, 6.0) - frustum(8.0, 4.0), 1e-9);

    // ---- errors ----
    let e = loft(&[LoftSection::at_z(0.0, a.clone()), LoftSection::at_z(5.0, pts(&circle(4.0, &Tess::with_fn(12)).unwrap()))], false, &t, 4).unwrap_err();
    assert!(e.message.contains("section 1 has 4 points") && e.message.contains("section 2 has 12"), "{e}");
    let e = loft(&[ring(0.0, 10.0), LoftSection::at_z(5.0, a.clone())], false, &t, 4).unwrap_err();
    assert!(e.message.contains("same number of holes"), "{e}");
    let e = loft(&[LoftSection::at_z(0.0, a.clone()), LoftSection::at_z(5.0, cw.clone())], false, &t, 4).unwrap_err();
    assert!(e.message.contains("other way round"), "{e}");
    assert!(loft(&[LoftSection::at_z(0.0, a.clone())], false, &t, 4).is_err());
    assert!(loft(&[LoftSection::at_z(0.0, a.clone()), LoftSection::at_z(0.0, a.clone())], false, &t, 4).unwrap_err().message.contains("same as"));
    // sections that pass through each other
    let tilted = LoftSection::at_frame(Frame::new([0.0, 0.0, 1.0], [0.0, 60.0, 0.0]).unwrap(), a.clone());
    let e = loft(&[LoftSection::at_z(0.0, a.clone()), tilted, LoftSection::at_z(2.0, a.clone())], false, &t, 4).unwrap_err();
    assert!(e.message.contains("crosses itself"), "{e}");
    // a bow-tie section
    let bow = LoftRing::Points(vec![[0.0, 0.0], [4.0, 4.0], [4.0, 0.0], [0.0, 4.0]]);
    assert!(loft(&[LoftSection::at_z(0.0, bow.clone()), LoftSection::at_z(3.0, bow)], false, &t, 4).is_err());
}

#[test]
fn lofted_outlines() {
    let t = Tess::default();
    // the README outline at two sizes, the corner radius different: joined corner to corner
    let (lo, hi) = (side(1.0, 6.0, &t), side(0.6, 2.0, &t));
    assert_ne!(lo.points.len(), hi.points.len());
    let secs = [LoftSection::at_z(0.0, LoftRing::Outline(lo.clone())), LoftSection::at_z(20.0, LoftRing::Outline(hi.clone()))];
    let m = loft(&secs, false, &t, 4).unwrap();
    let s = valid(&m, 4);
    let (a0, a1) = (lo.to_shape().unwrap().area(), hi.to_shape().unwrap().area());
    // between the two prisms, near the frustum formula (not exact: the sections are not similar)
    let frustum = 20.0 / 3.0 * (a0 + a1 + (a0 * a1).sqrt());
    assert!((s.volume / frustum - 1.0).abs() < 0.02, "{} {frustum}", s.volume);
    // the caps are the outlines themselves
    let bottom = projection(&m, true).unwrap();
    close(bottom.area(), a0, 1e-9);
    // corner 1 (the origin) of both sections is joined by one straight edge
    assert!(m.verts.contains(&[0.0, 0.0, 0.0]) && m.verts.contains(&[0.0, 0.0, 20.0]));
    // a sharp corner against a rounded one fans out
    let sharp = side(1.0, 0.0, &t);
    let m = loft(&[LoftSection::at_z(0.0, LoftRing::Outline(sharp.clone())), LoftSection::at_z(10.0, LoftRing::Outline(lo.clone()))], false, &t, 4).unwrap();
    valid(&m, 4);
    close(projection(&m, true).unwrap().area(), sharp.to_shape().unwrap().area(), 1e-9);
    // three sections, smooth
    let mid = side(0.8, 10.0, &t);
    let t0 = Instant::now();
    let m = loft(
        &[
            LoftSection::at_z(0.0, LoftRing::Outline(lo.clone())),
            LoftSection::at_z(12.0, LoftRing::Outline(mid)),
            LoftSection::at_frame(Frame::new([0.0, 0.0, 25.0], [8.0, 0.0, 0.0]).unwrap(), LoftRing::Outline(hi.clone())),
        ],
        true,
        &t,
        4,
    )
    .unwrap();
    println!("smooth loft of the README outline through 3 sections: {} triangles in {:?}", m.tris.len(), t0.elapsed());
    valid(&m, 4);
    assert!(self_intersections(&m).is_empty());
    // different item counts are refused with both counts
    let tri = Outline::from_points(&[[0.0, 0.0], [10.0, 0.0], [0.0, 10.0]]).resolve(&t).unwrap();
    let e = loft(&[LoftSection::at_z(0.0, LoftRing::Outline(lo)), LoftSection::at_z(5.0, LoftRing::Outline(tri))], false, &t, 4).unwrap_err();
    assert!(e.message.contains("section 1 has 4") && e.message.contains("section 2 has 3"), "{e}");
}

#[test]
fn shells() {
    let t = Tess::default();
    let sq = square(&SquareParams::new([40.0, 30.0]), &t).unwrap();
    let p = LinearExtrudeParams::new(20.0);
    let outer = 40.0 * 30.0 * 20.0;
    for (open, inner_h) in [(ShellOpen::Top, 18.0), (ShellOpen::Bottom, 18.0), (ShellOpen::Both, 20.0), (ShellOpen::None, 16.0)] {
        let m = shell_extrude(&sq, &p, 2.0, open, &t, 6).unwrap();
        let s = valid(&m, 6);
        close(s.volume, outer - 36.0 * 26.0 * inner_h, 1e-12);
        assert_eq!((s.min, s.max), ([0.0; 3], [40.0, 30.0, 20.0]));
        assert!(self_intersections(&m).is_empty());
    }
    // the cut through the middle is the wall
    let m = shell_extrude(&sq, &p, 2.0, ShellOpen::Top, &t, 6).unwrap();
    let cut = projection(&translate(&m, [0.0, 0.0, -10.0]).unwrap(), true).unwrap();
    close(cut.area(), 1200.0 - 36.0 * 26.0, 1e-12);
    assert_eq!(cut.contours().len(), 2);
    // rounded box, wall thinner than the corner radius; and thicker (inside corners become sharp)
    let rr = square(&SquareParams::new([40.0, 30.0]).r(5.0), &t).unwrap();
    for wall in [2.0, 5.0, 7.0] {
        let m = shell_extrude(&rr, &p, wall, ShellOpen::Top, &t, 6).unwrap();
        let s = valid(&m, 6);
        let inside = offset(&rr, -wall, Join::Miter, &t).unwrap();
        close(s.volume, rr.area() * 20.0 - inside.area() * (20.0 - wall), 1e-9);
    }
    // an L, a shape with a hole (the wall goes round the hole too), text
    let l = polygon(&[[0.0, 0.0], [30.0, 0.0], [30.0, 10.0], [10.0, 10.0], [10.0, 30.0], [0.0, 30.0]], None).unwrap();
    let holed = difference(&sq, &circle(5.0, &t).unwrap().translated([20.0, 15.0]).unwrap()).unwrap();
    for shape in [&l, &holed] {
        for open in [ShellOpen::Top, ShellOpen::None, ShellOpen::Both] {
            let m = shell_extrude(shape, &p, 1.5, open, &t, 6).unwrap();
            let s = valid(&m, 6);
            let inside = offset(shape, -1.5, Join::Miter, &t).unwrap();
            let h = match open {
                ShellOpen::Top => 18.5,
                ShellOpen::None => 17.0,
                _ => 20.0,
            };
            close(s.volume, shape.area() * 20.0 - inside.area() * h, 1e-9);
        }
    }
    // twisted and tapered
    let m = shell_extrude(&rr.translated([-20.0, -15.0]).unwrap(), &LinearExtrudeParams::new(30.0).twist(40.0).scale([0.7, 0.7]), 1.5, ShellOpen::Top, &t, 6).unwrap();
    let s = valid(&m, 6);
    assert!(self_intersections(&m).is_empty());
    let solid = linear_extrude(&rr.translated([-20.0, -15.0]).unwrap(), &LinearExtrudeParams::new(30.0).twist(40.0).scale([0.7, 0.7]), &t, 6).unwrap();
    assert!(s.volume < solid.volume() * 0.35 && s.volume > solid.volume() * 0.1, "{} {}", s.volume, solid.volume());
    // too thick: names the place
    let e = shell_extrude(&sq, &p, 15.0, ShellOpen::Top, &t, 6).unwrap_err();
    assert!(e.message.contains("too thick at the bottom") && e.message.contains("nothing is left"), "{e}");
    let e = shell_extrude(&sq, &LinearExtrudeParams::new(3.0), 2.0, ShellOpen::None, &t, 6).unwrap_err();
    assert!(e.message.contains("no room inside"), "{e}");
    let dumbbell = union(&union(&circle(10.0, &t).unwrap(), &circle(10.0, &t).unwrap().translated([40.0, 0.0]).unwrap()).unwrap(), &square(&SquareParams::new([40.0, 4.0]), &t).unwrap().translated([0.0, -2.0]).unwrap()).unwrap();
    let e = shell_extrude(&dumbbell, &p, 3.0, ShellOpen::Top, &t, 6).unwrap_err();
    assert!(e.message.contains("too thick") && e.message.contains("2 outlines"), "{e}");
    // treated rims are shelled too (see shell_rims)
    shell_extrude(&sq, &LinearExtrudeParams::new(20.0).fillet(2.0, 0.0), 2.0, ShellOpen::Top, &t, 6).unwrap().validate().unwrap();
    assert!(shell_extrude(&sq, &p, 0.0, ShellOpen::Top, &t, 6).is_err());
    assert_eq!(ShellOpen::parse("both").unwrap(), ShellOpen::Both);
    assert!(ShellOpen::parse("left").is_err());

    // ---- shell of a loft ----
    let secs = [
        LoftSection::at_z(0.0, LoftRing::Outline(side(1.0, 6.0, &t))),
        LoftSection::at_z(15.0, LoftRing::Outline(side(0.8, 8.0, &t))),
        LoftSection::at_z(30.0, LoftRing::Outline(side(0.9, 4.0, &t))),
    ];
    let solid = loft(&secs, false, &t, 6).unwrap();
    for (smooth, open) in [(false, ShellOpen::Top), (false, ShellOpen::None), (true, ShellOpen::Top), (true, ShellOpen::Both)] {
        let t0 = Instant::now();
        let m = shell_loft(&secs, smooth, 1.6, open, &t, 6).unwrap();
        let took = t0.elapsed();
        let s = valid(&m, 6);
        assert!(s.volume < solid.volume() * 0.4 && s.volume > solid.volume() * 0.1);
        // wall check: the cut half way up is the section minus its inset, on the ruled one
        if !smooth {
            let cut = projection(&translate(&m, [0.0, 0.0, -15.0 + 1e-9]).unwrap(), true).unwrap();
            let sec = side(0.8, 8.0, &t).to_shape().unwrap();
            let want = sec.area() - offset(&sec, -1.6, Join::Miter, &t).unwrap().area();
            close(cut.area(), want, 1e-6);
        }
        println!("shell of a 3-section loft (smooth {smooth}, {open:?}): {} triangles in {took:?}", s.tris);
    }
    // a cone-like loft closed at the bottom: floor thickness is the wall
    let ring = |z: f64, r: f64| LoftSection::at_z(z, pts(&circle(r, &Tess::with_fn(48)).unwrap()));
    let cup = shell_loft(&[ring(0.0, 20.0), ring(40.0, 30.0)], false, 2.0, ShellOpen::Top, &t, 6).unwrap();
    valid(&cup, 6);
    let floor = projection(&translate(&cup, [0.0, 0.0, -1.99]).unwrap(), true).unwrap();
    assert_eq!(floor.contours().len(), 1);
    let above = projection(&translate(&cup, [0.0, 0.0, -2.01]).unwrap(), true).unwrap();
    assert_eq!(above.contours().len(), 2);
    let e = shell_loft(&[ring(0.0, 20.0), ring(40.0, 1.5)], false, 2.0, ShellOpen::Top, &t, 6).unwrap_err();
    assert!(e.message.contains("too thick at section 2"), "{e}");
}

/// Random lofts and their shells: a valid solid that does not cross itself,
/// or a refusal that says why.
#[test]
fn random_lofts() {
    let t = Tess::default();
    let mut rng = Rng::new(99);
    let (mut lofts, mut shells, mut refused, mut tris) = (0, 0, 0, 0usize);
    let t0 = Instant::now();
    for round in 0..200 {
        let n = 3 + rng.below(30) as usize;
        let k = 2 + rng.below(4) as usize;
        let mut z = 0.0;
        let mut secs = Vec::new();
        for _ in 0..k {
            let (base, wob, lobes, phase) = (rng.range(8.0, 20.0), rng.range(0.0, 0.3), 1 + rng.below(4), rng.range(0.0, 6.0));
            let (cx, cy) = (rng.range(-3.0, 3.0), rng.range(-3.0, 3.0));
            let ring: Vec<[f64; 2]> = (0..n)
                .map(|i| {
                    let a = 2.0 * PI * i as f64 / n as f64;
                    let r = base * (1.0 + wob * (lobes as f64 * a + phase).sin());
                    [cx + r * a.cos(), cy + r * a.sin()]
                })
                .collect();
            let frame = Frame::new([0.0, 0.0, z], [rng.range(-8.0, 8.0), rng.range(-8.0, 8.0), 0.0]).unwrap();
            secs.push(LoftSection::at_frame(frame, LoftRing::Points(ring)));
            z += rng.range(6.0, 20.0);
        }
        let smooth = round % 2 == 0;
        match loft(&secs, smooth, &t, 4) {
            Ok(m) => {
                tris += valid(&m, 4).tris;
                lofts += 1;
                let open = [ShellOpen::Top, ShellOpen::Bottom, ShellOpen::Both, ShellOpen::None][round % 4];
                match shell_loft(&secs, smooth, rng.range(0.4, 3.0), open, &t, 4) {
                    Ok(s) => {
                        let st = valid(&s, 4);
                        assert!(st.volume < m.volume());
                        tris += st.tris;
                        shells += 1;
                    }
                    Err(e) => {
                        assert!(e.message.contains("too thick") || e.message.contains("crosses itself") || e.message.contains("no room") || e.message.contains("not a valid outline"), "{e}");
                        refused += 1;
                    }
                }
            }
            Err(e) => {
                assert!(e.message.contains("crosses itself") || e.message.contains("not a valid outline"), "{e}");
                refused += 1;
            }
        }
    }
    println!("random lofts: {lofts} built, {shells} shelled, {refused} refusals, {tris} triangles, {:?}", t0.elapsed());
    assert!(lofts > 150 && shells > 100);
}

/// Distance from a point to a triangle.
fn tri_dist(p: [f64; 3], t: [[f64; 3]; 3]) -> f64 {
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (ab, ac, ap) = (sub(t[1], t[0]), sub(t[2], t[0]), sub(p, t[0]));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    let at = |v: f64, w: f64| -> f64 {
        let q = [t[0][0] + ab[0] * v + ac[0] * w, t[0][1] + ab[1] * v + ac[1] * w, t[0][2] + ab[2] * v + ac[2] * w];
        dot(sub(p, q), sub(p, q)).sqrt()
    };
    if d1 <= 0.0 && d2 <= 0.0 {
        return at(0.0, 0.0);
    }
    let bp = sub(p, t[1]);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return at(1.0, 0.0);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return at(d1 / (d1 - d3), 0.0);
    }
    let cp = sub(p, t[2]);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return at(0.0, 1.0);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return at(0.0, d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return at(1.0 - w, w);
    }
    let denom = 1.0 / (va + vb + vc);
    at(vb * denom, vc * denom)
}

/// Thinnest and thickest place of a shell: the distance from every corner of
/// the inner skin to the outer skin. Corners in an open end plane are left
/// out when `skip_rim` (there the rim itself is the way out).
fn wall_range(shell: &Mesh, outer: &Mesh, open_z: &[f64], skip_rim: bool) -> (f64, f64) {
    let on_outer: std::collections::HashSet<[u64; 3]> = outer.verts.iter().map(|v| [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()]).collect();
    // the outer skin: the solid extrusion without the caps that were opened
    let skin: Vec<[[f64; 3]; 3]> = (0..outer.tris.len()).map(|t| outer.tri(t)).filter(|t| !open_z.iter().any(|z| t.iter().all(|p| p[2] == *z))).collect();
    let (mut lo, mut hi) = (f64::INFINITY, 0.0f64);
    for v in &shell.verts {
        if on_outer.contains(&[v[0].to_bits(), v[1].to_bits(), v[2].to_bits()]) {
            continue;
        }
        // (or a rounding error off it, where the opening meets the end of a fillet)
        if skip_rim && open_z.iter().any(|z| (v[2] - z).abs() < 1e-9) {
            continue;
        }
        let d = skin.iter().map(|t| tri_dist(*v, *t)).fold(f64::INFINITY, f64::min);
        lo = lo.min(d);
        hi = hi.max(d);
    }
    (lo, hi)
}

/// Volume of a box `a` x `b` x `h` with 45 degree rim chamfers `c0`, `c1`.
fn chamfered_box(a: f64, b: f64, h: f64, c0: f64, c1: f64) -> f64 {
    let lost = |c: f64| (a + b) * c * c - 4.0 * c * c * c / 3.0;
    a * b * h - lost(c0) - lost(c1)
}

#[test]
fn shell_rims() {
    let t = Tess::default();
    let sq = square(&SquareParams::new([40.0, 30.0]), &t).unwrap();
    let r2 = std::f64::consts::SQRT_2;
    // closed, chamfered at both ends: the inside is the parallel chamfer
    let p = LinearExtrudeParams::new(20.0).chamfer(3.0, 3.0);
    let outer = linear_extrude(&sq, &p, &t, 1).unwrap();
    close(outer.volume(), chamfered_box(40.0, 30.0, 20.0, 3.0, 3.0), 1e-12);
    let m = shell_extrude(&sq, &p, 2.0, ShellOpen::None, &t, 1).unwrap();
    m.validate().unwrap();
    let ci = 3.0 - (2.0 - r2) * 2.0;
    close(m.volume(), outer.volume() - chamfered_box(36.0, 26.0, 16.0, ci, ci), 1e-12);
    let (lo, hi) = wall_range(&m, &outer, &[], false);
    assert!((lo - 2.0).abs() < 1e-9 && hi < 2.0 * 3f64.sqrt() + 1e-9, "{lo} {hi}");
    // open top: the inner skin runs on to the end plane, the rim is flat and 1.414 wall wide
    let m = shell_extrude(&sq, &p, 2.0, ShellOpen::Top, &t, 1).unwrap();
    valid(&m, 1);
    assert!(self_intersections(&m).is_empty());
    let co = 3.0 + (r2 - 1.0) * 2.0;
    close(m.volume(), outer.volume() - chamfered_box(36.0, 26.0, 18.0, ci, co), 1e-12);
    let (lo, hi) = wall_range(&m, &outer, &[20.0], false);
    assert!((lo - 2.0).abs() < 1e-9 && hi < 2.0 * 3f64.sqrt() + 1e-9, "{lo} {hi}");
    // the opening is the outline inset by c + 1.414 wall
    let rim: Vec<&[f64; 3]> = m.verts.iter().filter(|v| v[2] == 20.0).collect();
    let inner_x = rim.iter().map(|v| v[0]).filter(|x| *x > 3.5).fold(f64::INFINITY, f64::min);
    close(inner_x, 3.0 + r2 * 2.0, 1e-12);
    // both ends open, different treatments; a flare at the bottom
    let p = LinearExtrudeParams::new(20.0).chamfer(-3.0, 1.5);
    let outer = linear_extrude(&sq, &p, &t, 1).unwrap();
    let m = shell_extrude(&sq, &p, 2.0, ShellOpen::Both, &t, 1).unwrap();
    valid(&m, 1);
    let (lo, hi) = wall_range(&m, &outer, &[0.0, 20.0], false);
    assert!((lo - 2.0).abs() < 1e-9 && hi < 4.0, "{lo} {hi}");
    let s = valid(&m, 1);
    assert_eq!((s.min[0], s.max[0]), (-3.0, 43.0));
    // a small flare does not reach the inside: plain inner wall
    let small = LinearExtrudeParams::new(20.0).chamfer(-0.5, 0.0);
    let m = shell_extrude(&sq, &small, 2.0, ShellOpen::Bottom, &t, 1).unwrap();
    valid(&m, 1);
    close(m.volume(), linear_extrude(&sq, &small, &t, 1).unwrap().volume() - 36.0 * 26.0 * 18.0, 1e-12);
    // fillets on a round can: closed bottom, open top
    let disc = circle(20.0, &t).unwrap();
    for (rb, rt, open) in [(5.0, 0.0, ShellOpen::Top), (5.0, 4.0, ShellOpen::Top), (5.0, 5.0, ShellOpen::None), (1.0, 6.0, ShellOpen::Bottom), (3.0, 3.0, ShellOpen::Both)] {
        let p = LinearExtrudeParams::new(30.0).fillet(rb, rt);
        let outer = linear_extrude(&disc, &p, &t, 1).unwrap();
        let t0 = Instant::now();
        let m = shell_extrude(&disc, &p, 1.6, open, &t, 1).unwrap();
        let took = t0.elapsed();
        m.validate().unwrap();
        let opened: Vec<f64> = match open {
            ShellOpen::Top => vec![30.0],
            ShellOpen::Bottom => vec![0.0],
            ShellOpen::Both => vec![0.0, 30.0],
            ShellOpen::None => vec![],
        };
        let (lo, hi) = wall_range(&m, &outer, &opened, true);
        println!("can, fillet {rb}/{rt}, open {open:?}: wall {lo:.4} .. {hi:.4}, {} triangles, {took:?}", m.tris.len());
        // facets of the two skins do not line up: allow the facet error
        assert!(lo > 1.6 - 0.03 && hi < 1.6 * 1.5, "{lo} {hi}");
        // an open filleted end keeps a lip: the opening is the outline inset by the fillet
        for (z, r) in [(0.0, rb), (30.0, rt)] {
            if opened.contains(&z) {
                let reach = m.verts.iter().filter(|v| v[2] == z).map(|v| v[0].hypot(v[1])).fold(f64::INFINITY, f64::min);
                assert!((reach - (20.0 - r.max(1.6))).abs() < 0.05, "{reach}");
            }
        }
    }
    // an outline with a hole and rounded corners, chamfered
    let plate = difference(&square(&SquareParams::new([50.0, 40.0]).r(6.0), &t).unwrap(), &circle(8.0, &t).unwrap().translated([25.0, 20.0]).unwrap()).unwrap();
    let p = LinearExtrudeParams::new(15.0).chamfer(1.0, 2.0);
    let outer = linear_extrude(&plate, &p, &t, 1).unwrap();
    let m = shell_extrude(&plate, &p, 1.2, ShellOpen::Top, &t, 1).unwrap();
    m.validate().unwrap();
    let (lo, hi) = wall_range(&m, &outer, &[15.0], false);
    println!("plate with a hole, chamfered: wall {lo:.4} .. {hi:.4}, {} triangles", m.tris.len());
    assert!(lo > 1.2 - 0.03 && hi < 1.2 * 1.8, "{lo} {hi}");
    // refusals that say why
    let e = shell_extrude(&sq, &LinearExtrudeParams::new(20.0).chamfer(2.0, 2.0).twist(30.0), 2.0, ShellOpen::Top, &t, 1).unwrap_err();
    assert!(e.message.contains("together with twist= or scale="), "{e}");
    let e = shell_extrude(&sq, &LinearExtrudeParams::new(20.0).chamfer(2.0, 2.0), 16.0, ShellOpen::Top, &t, 1).unwrap_err();
    assert!(e.message.contains("leaves no room inside"), "{e}");
    let e = shell_extrude(&sq, &LinearExtrudeParams::new(20.0).chamfer(2.0, 13.0), 2.0, ShellOpen::Top, &t, 1).unwrap_err();
    assert!(e.message.contains("chamfer of 13 at the open top closes the opening"), "{e}");
    let e = shell_extrude(&disc, &LinearExtrudeParams::new(60.0).fillet(0.0, 20.0), 2.0, ShellOpen::Top, &t, 1).unwrap_err();
    assert!(e.message.contains("closes the opening"), "{e}");
}
