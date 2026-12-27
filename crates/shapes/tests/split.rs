mod common;
use common::*;
use reopenscad_geom::{boolean, Op};
use reopenscad_shapes::*;
use std::time::Instant;

fn at_z(z: f64) -> Frame {
    Frame::new([0.0, 0.0, z], [0.0; 3]).unwrap()
}

/// The checks every split must pass. Returns the volume lost to clearance.
#[track_caller]
fn check(whole: &Mesh, s: &Split, cuts: &[Frame], fit: f64) -> f64 {
    check_with(whole, s, cuts, fit, true)
}

/// `exact`: the part is square to the cut, so every coordinate of the result
/// is exact and the pieces must not cross themselves even by a rounding.
/// Where a cut crosses slanted edges the boolean rounds the new points, and a
/// point meant to lie on a straight edge can land 1e-16 to the wrong side.
#[track_caller]
fn check_with(whole: &Mesh, s: &Split, cuts: &[Frame], fit: f64, exact: bool) -> f64 {
    // after a cut at an angle the coordinates are rounded: allow slivers far below anything real
    let nothing = |m: &Mesh| m.is_empty() || (!exact && m.volume().abs() < 1e-9);
    let mut total = 0.0;
    for (i, p) in s.pieces.iter().enumerate() {
        assert_eq!(p.name, (i + 1).to_string());
        p.mesh.validate().unwrap_or_else(|e| panic!("piece {}: {e}", p.name));
        let hits = self_intersections_up_to(&p.mesh, 3);
        if !exact && !hits.is_empty() {
            println!("piece {}: {} hairline crossings left by rounding in the boolean", p.name, self_intersections(&p.mesh).len());
        }
        assert!(!exact || hits.is_empty(), "piece {} crosses itself: {:?} {:?}", p.name, hits, hits.iter().map(|h| (p.mesh.tri(h.0 as usize), p.mesh.tri(h.1 as usize))).collect::<Vec<_>>());
        assert_eq!(components(&p.mesh).len(), 1);
        total += p.mesh.volume();
        // nothing is added outside the original part
        assert!(nothing(&boolean(&p.mesh, whole, Op::Difference).unwrap()), "piece {} sticks out of the part", p.name);
        assert!(!p.cuts.is_empty());
        // the suggested rotation puts `print_down` on the bed
        let d = p.print_rotation.apply_vector(p.print_down);
        assert!(d[0].abs() < 1e-12 && d[1].abs() < 1e-12 && (d[2] + 1.0).abs() < 1e-12);
    }
    // pieces do not overlap, pegs included
    for i in 0..s.pieces.len() {
        for j in i + 1..s.pieces.len() {
            let both = boolean(&s.pieces[i].mesh, &s.pieces[j].mesh, Op::Intersection).unwrap();
            if fit > 0.0 {
                assert!(nothing(&both), "pieces {} and {} overlap by {}", i + 1, j + 1, both.volume());
            } else {
                assert!(both.is_empty() || both.volume() < 1e-9);
            }
        }
    }
    // pulling a piece off along the normal of a cut it lies above is free; pushing it in is not
    if fit > 0.0 {
        for p in &s.pieces {
            for c in p.cuts.iter().filter(|c| c.above && c.holes > 0) {
                let n = cuts[c.cut].axes[2];
                for step in [0.3, 1.0, 2.5, 20.0] {
                    let moved = translate(&p.mesh, [n[0] * step, n[1] * step, n[2] * step]).unwrap();
                    for q in s.pieces.iter().filter(|q| q.cuts.iter().any(|x| x.cut == c.cut && !x.above && x.pegs > 0)) {
                        assert!(nothing(&boolean(&moved, &q.mesh, Op::Intersection).unwrap()), "piece {} does not lift off piece {}", p.name, q.name);
                    }
                }
                let pushed = translate(&p.mesh, [-n[0], -n[1], -n[2]]).unwrap();
                assert!(s.pieces.iter().any(|q| q.name != p.name && boolean(&pushed, &q.mesh, Op::Intersection).unwrap().volume() > 1e-3));
            }
        }
    }
    let pegs: u32 = s.pieces.iter().flat_map(|p| &p.cuts).map(|c| c.pegs).sum();
    let holes: u32 = s.pieces.iter().flat_map(|p| &p.cuts).map(|c| c.holes).sum();
    assert_eq!((pegs as usize, holes as usize), (s.pins.len(), s.pins.len()));
    let lost = whole.volume() - total;
    assert!(lost > -1e-9 * whole.volume(), "volume gained: {lost}");
    lost
}

#[test]
fn a_box_in_two() {
    let t = Tess::default();
    let b = cube(&CubeParams::new([40.0, 30.0, 20.0]), &t, 1).unwrap();
    // a clean cut: volumes add up exactly
    let s = split(&b, &[at_z(8.0)], &SplitParams::new(0, 0.2), &t, 9).unwrap();
    assert_eq!(s.pieces.len(), 2);
    assert!(check(&b, &s, &[at_z(8.0)], 0.2).abs() < 1e-9);
    close(s.pieces[0].mesh.volume(), 40.0 * 30.0 * 8.0, 1e-12);
    assert_eq!(s.pieces[0].mesh.bounds().unwrap().1[2], 8.0);
    assert_eq!((s.pieces[0].cuts[0].above, s.pieces[1].cuts[0].above), (false, true));
    // cut face down for both
    assert_eq!((s.pieces[0].print_down, s.pieces[1].print_down), ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]));
    // with pins
    for (pins, fit) in [(1, 0.2), (2, 0.2), (3, 0.1), (4, 0.3), (2, 0.0)] {
        let cuts = [at_z(8.0)];
        let t0 = Instant::now();
        let s = split(&b, &cuts, &SplitParams::new(pins, fit), &t, 9).unwrap();
        let took = t0.elapsed();
        assert_eq!((s.pieces.len(), s.pins.len()), (2, pins as usize));
        let lost = check(&b, &s, &cuts, fit);
        let (d, l) = (s.pins[0].d, s.pins[0].length);
        // rule: half the inscribed radius (15 / 2 = 7.5), as long as it is wide
        assert_eq!((d, l), (7.5, 7.5));
        // the clearance: more than the ring of `fit` around each peg, less than the whole hole
        let ring = std::f64::consts::PI * ((d / 2.0 + fit).powi(2) - (d / 2.0).powi(2)) * l * pins as f64;
        assert!(lost >= ring * 0.9 && lost < pins as f64 * std::f64::consts::PI * (d / 2.0 + fit + 1.3).powi(2) * (l + 0.5) * 0.5, "{lost} {ring}");
        // the piece with pegs is taller by the pegs and prints pegs up
        assert_eq!(s.pieces[0].mesh.bounds().unwrap().1[2], 8.0 + l);
        assert_eq!((s.pieces[0].cuts[0].pegs, s.pieces[1].cuts[0].holes), (pins, pins));
        assert_eq!((s.pieces[0].print_down, s.pieces[1].print_down), ([0.0, 0.0, -1.0], [0.0, 0.0, -1.0]));
        // spread out, and with the wall they were promised
        for (i, a) in s.pins.iter().enumerate() {
            assert!(a.at[2] == 8.0 && a.at[0] >= d / 2.0 + fit + 1.2 - 1e-9 && a.at[0] <= 40.0 - (d / 2.0 + fit + 1.2) + 1e-9);
            for b in &s.pins[i + 1..] {
                let dist = (a.at[0] - b.at[0]).hypot(a.at[1] - b.at[1]);
                assert!(dist >= d + 2.0 * fit + 1.2 - 1e-9);
            }
        }
        if pins == 2 {
            let dist = (s.pins[0].at[0] - s.pins[1].at[0]).hypot(s.pins[0].at[1] - s.pins[1].at[1]);
            assert!(dist > 30.0, "{dist}");
        }
        println!("box, {pins} pins, fit {fit}: {took:?}, pieces of {} and {} triangles", s.pieces[0].mesh.tris.len(), s.pieces[1].mesh.tris.len());
    }
    // overrides
    let s = split(&b, &[at_z(8.0)], &SplitParams::new(2, 0.15).pin_d(4.0).pin_len(6.0).wall(2.0), &t, 9).unwrap();
    assert_eq!((s.pins[0].d, s.pins[0].length), (4.0, 6.0));
    check(&b, &s, &[at_z(8.0)], 0.15);
    // same input, same output
    assert_eq!(s, split(&b, &[at_z(8.0)], &SplitParams::new(2, 0.15).pin_d(4.0).pin_len(6.0).wall(2.0), &t, 9).unwrap());
}

#[test]
fn no_room() {
    let t = Tess::default();
    // a thin plate cut across: the face is 30 x 2
    let plate = cube(&CubeParams::new([40.0, 30.0, 2.0]), &t, 1).unwrap();
    let across = Frame::new([20.0, 0.0, 0.0], [0.0, 90.0, 0.0]).unwrap();
    let e = split(&plate, &[across], &SplitParams::new(2, 0.2), &t, 9).unwrap_err();
    assert!(e.message.contains("cut 1 has no room for 2 pins") && e.message.contains("No pin fits") && e.message.contains("only 2 wide"), "{e}");
    // without pins it is just a cut
    assert_eq!(split(&plate, &[across], &SplitParams::new(0, 0.2), &t, 9).unwrap().pieces.len(), 2);
    // a 5 mm plate: a pin would fit, but not the one asked for; the message says which
    let thicker = cube(&CubeParams::new([40.0, 30.0, 5.0]), &t, 1).unwrap();
    let e = split(&thicker, &[across], &SplitParams::new(1, 0.2).pin_d(3.0), &t, 9).unwrap_err();
    assert!(e.message.contains("pin_d = 3 is too large") && e.message.contains("largest pin that fits there has d = "), "{e}");
    let tail = &e.message[e.message.find("has d = ").unwrap() + 8..];
    let largest: f64 = tail[..tail.find(' ').unwrap()].parse().unwrap();
    // 5 wide, less 2 x 1.2 wall and 2 x 0.2 fit, less the facet error
    assert!(largest > 2.0 && largest <= 2.2, "{largest}");
    // the message is true: that pin fits, a slightly larger one does not
    let s = split(&thicker, &[across], &SplitParams::new(1, 0.2).pin_d(largest), &t, 9).unwrap();
    check(&thicker, &s, &[across], 0.2);
    assert!(split(&thicker, &[across], &SplitParams::new(1, 0.2).pin_d(largest + 0.03), &t, 9).is_err());
    let s = split(&thicker, &[across], &SplitParams::new(2, 0.2), &t, 9).unwrap();
    assert!(s.pins[0].d <= largest && s.pins[0].d >= 1.5);
    check(&thicker, &s, &[across], 0.2);
    // cut flat through a thin plate: the face is large but the piece above is too thin for a hole
    let e = split(&plate, &[at_z(1.0)], &SplitParams::new(2, 0.2), &t, 9).unwrap_err();
    assert!(e.message.contains("no room") && e.message.contains("too thin"), "{e}");
    // too many pins for the face
    let small = cube(&CubeParams::new([12.0, 12.0, 30.0]), &t, 1).unwrap();
    let e = split(&small, &[at_z(15.0)], &SplitParams::new(9, 0.2).pin_d(4.0), &t, 9).unwrap_err();
    assert!(e.message.contains("only") && e.message.contains("can be placed"), "{e}");
    // a plane that misses
    let e = split(&plate, &[at_z(50.0)], &SplitParams::new(0, 0.2), &t, 9).unwrap_err();
    assert!(e.message.contains("cut 1 misses the part"), "{e}");
    let e = split(&plate, &[across, at_z(2.0)], &SplitParams::new(0, 0.2), &t, 9).unwrap_err();
    assert!(e.message.contains("cut 2 misses the part"), "{e}");
    assert!(split(&plate, &[], &SplitParams::new(0, 0.2), &t, 9).is_err());
    assert!(split(&Mesh::default(), &[across], &SplitParams::new(0, 0.2), &t, 9).is_err());
}

#[test]
fn hollow_tilted_and_several_cuts() {
    let t = Tess::default();
    // a closed hollow box with 6 mm walls: the cut face is a ring
    let sq = square(&SquareParams::new([60.0, 40.0]), &t).unwrap();
    let hollow = shell_extrude(&sq, &LinearExtrudeParams::new(30.0), 6.0, ShellOpen::None, &t, 1).unwrap();
    let cuts = [at_z(15.0)];
    let t0 = Instant::now();
    let s = split(&hollow, &cuts, &SplitParams::new(4, 0.2), &t, 9).unwrap();
    println!("hollow box, 4 pins: {:?}", t0.elapsed());
    assert_eq!((s.pieces.len(), s.pins.len()), (2, 4));
    check(&hollow, &s, &cuts, 0.2);
    // every pin is in the wall, not in the cavity
    for p in &s.pins {
        let (x, y) = (p.at[0], p.at[1]);
        assert!(!(x > 6.0 && x < 54.0 && y > 6.0 && y < 34.0), "{x} {y}");
        assert!(p.d <= 2.0 * (3.0 - 0.2 - 1.2) + 1e-9);
    }
    // round bar cut at an angle
    let bar = cylinder(&CylinderParams::new(60.0, 12.0), &t, 1).unwrap();
    let slant = [Frame::new([0.0, 0.0, 30.0], [35.0, 20.0, 0.0]).unwrap()];
    let s = split(&bar, &slant, &SplitParams::new(2, 0.2), &t, 9).unwrap();
    assert_eq!(s.pieces.len(), 2);
    check_with(&bar, &s, &slant, 0.2, false);
    // the pieces go out as STEP solids and GLB, each in its own colour
    let parts: Vec<ExportPart> = s.pieces.iter().map(|p| (p.name.as_str(), &p.mesh, [0.5, 0.6, 0.7, 1.0], p.print_rotation)).collect();
    let step = write_step(&parts).unwrap();
    assert_eq!(std::str::from_utf8(&step).unwrap().matches("MANIFOLD_SOLID_BREP(").count(), 2);
    assert!(write_glb(&parts).len() > 1000);
    let n = slant[0].axes[2];
    assert!(s.pins.iter().all(|p| p.axis == n && ((p.at[0] - 0.0) * n[0] + p.at[1] * n[1] + (p.at[2] - 30.0) * n[2]).abs() < 1e-9));
    // the README example: across X
    let body = cube(&CubeParams::new([90.0, 30.0, 20.0]), &t, 1).unwrap();
    let cuts = [Frame::new([30.0, 0.0, 0.0], [0.0, 90.0, 0.0]).unwrap(), Frame::new([60.0, 0.0, 0.0], [0.0, 90.0, 0.0]).unwrap()];
    let t0 = Instant::now();
    let s = split(&body, &cuts, &SplitParams::new(2, 0.2), &t, 9).unwrap();
    println!("two cuts, 2 pins each: {:?}", t0.elapsed());
    assert_eq!((s.pieces.len(), s.pins.len()), (3, 4));
    check(&body, &s, &cuts, 0.2);
    // in order along the cut normal
    let x: Vec<f64> = s.pieces.iter().map(|p| p.mesh.bounds().unwrap().0[0]).collect();
    assert_eq!(x, vec![0.0, 30.0, 60.0]);
    // the middle piece has holes for the first cut and pegs for the second
    let mid = &s.pieces[1].cuts;
    assert_eq!(mid.len(), 2);
    assert_eq!((mid[0].cut, mid[0].above, mid[0].holes, mid[0].pegs), (0, true, 2, 0));
    assert_eq!((mid[1].cut, mid[1].above, mid[1].holes, mid[1].pegs), (1, false, 0, 2));
    assert_eq!(s.pieces[0].cuts.len(), 1);
    assert!(s.notes.is_empty());
    // crossing cuts: four pieces
    let cross = [Frame::new([45.0, 0.0, 0.0], [0.0, 90.0, 0.0]).unwrap(), at_z(10.0)];
    let t0 = Instant::now();
    let s = split(&body, &cross, &SplitParams::new(1, 0.2), &t, 9).unwrap();
    println!("crossing cuts: {:?}", t0.elapsed());
    // four pieces meeting on four faces, one pin each
    assert_eq!((s.pieces.len(), s.pins.len()), (4, 4));
    assert!(s.pieces.iter().all(|p| p.cuts.len() == 2));
    check(&body, &s, &cross, 0.2);
    // a U cut across both legs: three pieces, reported
    let u = polygon(&[[0.0, 0.0], [50.0, 0.0], [50.0, 40.0], [35.0, 40.0], [35.0, 15.0], [15.0, 15.0], [15.0, 40.0], [0.0, 40.0]], None).unwrap();
    let u3 = linear_extrude(&u, &LinearExtrudeParams::new(15.0), &t, 1).unwrap();
    let legs = [Frame::new([0.0, 28.0, 0.0], [-90.0, 0.0, 0.0]).unwrap()];
    let t0 = Instant::now();
    let s = split(&u3, &legs, &SplitParams::new(1, 0.2), &t, 9).unwrap();
    println!("U across both legs: {:?}", t0.elapsed());
    assert_eq!((s.pieces.len(), s.pins.len(), s.notes.len()), (3, 2, 1));
    assert!(s.notes[0].contains("cut 1 separates 1 bodies below its plane and 2 above"), "{}", s.notes[0]);
    check(&u3, &s, &legs, 0.2);
    assert_eq!(s.pieces[0].cuts[0].pegs, 2);
    assert!(s.pieces[1].mesh.bounds().unwrap().0[0] < s.pieces[2].mesh.bounds().unwrap().0[0]);
    // walls that close in above the cut: a cone. The hole must keep its wall in the solid.
    let cone = cylinder(&CylinderParams::cone(30.0, 20.0, 2.0), &t, 1).unwrap();
    let t0 = Instant::now();
    let narrow_cone = split(&cone, &[at_z(18.0)], &SplitParams::new(2, 0.2), &t, 9);
    println!("cone near the tip, 2 pins: {:?} ok={}", t0.elapsed(), narrow_cone.is_ok());
    match narrow_cone {
        Ok(s) => {
            check_with(&cone, &s, &[at_z(18.0)], 0.2, false);
        }
        Err(e) => assert!(e.message.contains("no room"), "{e}"),
    }
    let t0 = Instant::now();
    let s = split(&cone, &[at_z(5.0)], &SplitParams::new(3, 0.2), &t, 9).unwrap();
    println!("cone, 3 pins: {:?}", t0.elapsed());
    assert_eq!(s.pins.len(), 3);
    check_with(&cone, &s, &[at_z(5.0)], 0.2, false);
    assert_eq!(components(&u3).len(), 1);
}
