//! Fast checks of the lighten engine.
use reopenscad_geom::testkit::cuboid;
use reopenscad_geom::Mesh;
use reopenscad_lighten::*;
use reopenscad_structure::{GridSize, Load, LoadKind, Material, Print, Region, Support, SupportKind, Verdict};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn bx(lo: [f64; 3], hi: [f64; 3]) -> Region {
    Region::Box { lo, hi }
}
fn fix(name: &str, r: Region, axes: [bool; 3]) -> Support {
    Support { name: name.into(), kind: SupportKind::Fix { region: r, axes } }
}
fn force(name: &str, r: Region, f: [f64; 3]) -> Load {
    Load { name: name.into(), kind: LoadKind::Force { region: r, force: f } }
}

/// A cantilever 40 x 8 x 16 held at x = 0, pushed down at the middle of its end face.
fn cantilever(m: &Mesh, target: f64) -> LightenProblem<'_> {
    let mut p = LightenProblem::new(m, Material::builtin("AL6061-T6").unwrap(), Target::Fraction(target)).setup(
        "tip",
        vec![fix("wall", bx([0.0; 3], [0.0, 8.0, 16.0]), [true; 3])],
        vec![force("tip", bx([40.0, 0.0, 6.0], [40.0, 8.0, 10.0]), [0.0, 0.0, -100.0])],
    );
    p.grid = GridSize::Size(1.0);
    p.min_member = Some(4.0);
    p.max_iterations = 60;
    p
}

fn bytes(m: &Mesh) -> Vec<u8> {
    let mut b = Vec::new();
    for v in &m.verts {
        for x in v {
            b.extend_from_slice(&x.to_bits().to_le_bytes());
        }
    }
    for t in &m.tris {
        for i in t {
            b.extend_from_slice(&i.to_le_bytes());
        }
    }
    b
}

#[test]
fn cantilever_end_to_end() {
    let m = cuboid([0.0; 3], [40.0, 8.0, 16.0], 0);
    let r = lighten(&cantilever(&m, 0.4)).unwrap();
    let part = r.mesh.as_ref().unwrap();
    part.validate().unwrap();
    r.surface.as_ref().unwrap().validate().unwrap();
    let last = r.history.last().unwrap();
    eprintln!(
        "cantilever: {} cells, {} iterations (converged {}), compliance {:.4} (envelope {:.4}), grey {:.3}; part {} triangles, volume {:.2} % of the envelope, bodies {}, thinnest {:.2} mm (5 % under {:.2}), removed thin cells {}",
        r.cells,
        r.history.len(),
        r.converged,
        r.compliance[0],
        r.envelope_compliance[0],
        last.grey,
        part.tris.len(),
        100.0 * r.volume / r.envelope_volume,
        r.bodies,
        r.thinnest,
        r.thin_5pct,
        r.cleaned.thin_cells
    );
    assert_eq!(r.bodies, 1);
    // 3 %: removing members thinner than asked takes priority over hitting the volume exactly.
    // What walls against the outside needed comes on top, at most 5 % of the envelope.
    let over = r.volume / r.envelope_volume - r.cleaned.added - 0.4;
    assert!(over.abs() < 0.03 * 0.4 && (0.0..=0.05).contains(&r.cleaned.added), "volume {}, added {}", r.volume / r.envelope_volume, r.cleaned.added);
    assert!((last.kept - 0.4).abs() < 1e-3);
    assert_eq!((r.cleaned.islands, r.cleaned.hollows), (0, 0));
    // Lighter costs stiffness, but far less than the same material spread evenly (1 / 0.4^3 = 15.6 times).
    let ratio = r.compliance[0] / r.envelope_compliance[0];
    assert!(ratio > 1.0 && ratio < 8.0, "compliance ratio {ratio}");
    // The finished shape, solved again: the same stiffness within 25 % (the field's half-dense cells count for little), and safe.
    let rep = r.verified[0].report.as_ref().unwrap();
    let optimiser = r.compliance[0] / 100.0;
    eprintln!("verified: mass {:.2} g, movement {:.4} mm [{:.4}, {:.4}] against {optimiser:.4} from the field, safety {:.2} [{:.2}, {:.2}], {:?}", rep.solved.mass, rep.deflection.value, rep.deflection.lo, rep.deflection.hi, rep.safety.value, rep.safety.lo, rep.safety.hi, rep.safe);
    // Not softer than the field said by more than a quarter; stiffer it may be (walls against the outside add material).
    assert!((0.5..1.25).contains(&(rep.deflection.value / optimiser)));
    assert!((rep.solved.mass / (2.70e-3 * r.volume) - 1.0).abs() < 0.02);
    assert_eq!(rep.safe, Verdict::Pass);
    // All but 5 % of the material is in members of the asked size less a cell.
    assert!(r.thin_5pct >= 4.0 - 1.0 - 1e-9, "5 % under {}", r.thin_5pct);
    // The field can be read.
    let f = &r.field;
    assert!((f.kept() - 0.4).abs() < 1e-3);
    assert_eq!(f.sample([0.5, 4.0, 8.0]), Some(1.0), "the mount is kept");
    assert!(f.sample([50.0, 0.0, 0.0]).is_none());
    assert!(f.kept_in([0.0, 0.0, 0.0], [4.0, 8.0, 16.0]).unwrap() > 0.9);
    assert_eq!(f.cells().count(), r.cells);
}

#[test]
fn same_bytes_for_any_thread_count() {
    let m = cuboid([0.0; 3], [40.0, 8.0, 16.0], 0);
    let mut seen: Option<(Vec<u8>, u64)> = None;
    for threads in [1, 2, 8] {
        let mut p = cantilever(&m, 0.4);
        p.threads = threads;
        p.max_iterations = 30;
        let r = lighten(&p).unwrap();
        let got = (bytes(r.mesh.as_ref().unwrap()), r.field.fingerprint());
        eprintln!("{threads} threads: field {:016x}, mesh {} bytes", got.1, got.0.len());
        match &seen {
            None => seen = Some(got),
            Some(first) => assert!(*first == got, "{threads} threads differ"),
        }
    }
}

/// The MBB half beam, 60 x 20 cells, one cell thick, half the volume, unit
/// stiffness and load. Published for this case with the 88-line code:
/// compliance 216.8 (sensitivity filter) and 233.7 (density filter). Those
/// are for 4-node plane-stress squares and a cone filter of radius 2.4;
/// here: 8-node cubes with internal modes, a Gaussian filter and a threshold.
#[test]
fn mbb_beam_against_published() {
    let m = cuboid([0.0; 3], [60.0, 1.0, 20.0], 0);
    let unit = Material::metal("unit", 1.0, 1.0, 0.3, 1.0, None);
    let mut p = LightenProblem::new(&m, unit, Target::Fraction(0.5)).setup(
        "mbb",
        vec![fix("mirror", bx([0.0; 3], [0.0, 1.0, 20.0]), [true, true, false]), fix("roller", bx([59.0, 0.0, 0.0], [60.0, 1.0, 0.0]), [false, false, true])],
        vec![force("load", bx([0.0, 0.0, 20.0], [1.0, 1.0, 20.0]), [0.0, 0.0, -1.0])],
    );
    p.grid = GridSize::Size(1.0);
    p.min_member = Some(3.0);
    p.keep_mounts = false;
    p.suggest = true;
    let r = lighten(&p).unwrap();
    let last = r.history.last().unwrap();
    // Members: runs of solid cells along the column x = 30.
    let mut runs = 0;
    let mut solid = false;
    for k in 0..20 {
        let now = r.field.sample([30.5, 0.5, k as f64 + 0.5]).unwrap() > 0.5;
        if now && !solid {
            runs += 1;
        }
        solid = now;
    }
    eprintln!("MBB 60 x 20: compliance {:.2} after {} iterations (converged {}), solid envelope {:.2}, grey {:.3}, members crossed at x = 30: {runs}", r.compliance[0], r.history.len(), r.converged, r.envelope_compliance[0], last.grey);
    assert!(r.compliance[0] > 0.85 * 216.8 && r.compliance[0] < 1.15 * 233.7, "compliance {}", r.compliance[0]);
    assert!((2..=4).contains(&runs));
}

#[test]
fn mirror_plane_gives_a_mirrored_field() {
    let m = cuboid([0.0; 3], [30.0, 12.0, 10.0], 0);
    let run = |planes: Vec<SymPlane>| {
        // The load sits off the middle: only the plane makes the field symmetric.
        let mut p = LightenProblem::new(&m, Material::builtin("AL6061-T6").unwrap(), Target::Fraction(0.4)).setup(
            "side",
            vec![fix("wall", bx([0.0; 3], [0.0, 12.0, 10.0]), [true; 3])],
            vec![force("tip", bx([30.0, 0.0, 3.0], [30.0, 4.0, 7.0]), [0.0, 0.0, -100.0])],
        );
        p.grid = GridSize::Size(1.0);
        p.min_member = Some(3.0);
        p.max_iterations = 40;
        p.suggest = true;
        p.symmetry = planes;
        let r = lighten(&p).unwrap();
        let mut worst = 0.0f32;
        for (q, v) in r.field.cells() {
            let other = r.field.sample([q[0] as f64 + 0.5, 12.0 - (q[1] as f64 + 0.5), q[2] as f64 + 0.5]).unwrap();
            worst = worst.max((v - other).abs());
        }
        worst
    };
    let free = run(Vec::new());
    let mirrored = run(vec![SymPlane { point: [0.0, 6.0, 0.0], normal: [0.0, 1.0, 0.0] }]);
    eprintln!("largest difference between a cell and its mirror image: {free:.3} without the plane, {mirrored:.2e} with it");
    assert!(free > 0.3 && mirrored < 1e-5);
}

#[test]
fn overhang_rule() {
    let m = cuboid([0.0; 3], [40.0, 8.0, 16.0], 0);
    let mut out = Vec::new();
    for angle in [None, Some(45.0)] {
        let mut p = cantilever(&m, 0.45);
        p.overhang = angle;
        let r = lighten(&p).unwrap();
        let part = r.mesh.as_ref().unwrap();
        part.validate().unwrap();
        let (bad, all) = r.overhang_area;
        // A second, steeper limit for the measurement: facets from a grid scatter around the target.
        let at35 = shape::overhang_area(part, [0.0, 0.0, 1.0], 35.0).0;
        eprintln!("overhang rule {angle:?}: compliance {:.4}, area flatter than 45 degrees {bad:.1} mm2, flatter than 35 degrees {at35:.1} mm2, of {all:.1} mm2; bodies {}, volume {:.1} %; {:?}", r.compliance[0], r.bodies, 100.0 * r.volume / r.envelope_volume, r.warnings);
        // Where the rest hangs: within the solid kept at the load (the last 4 mm), or elsewhere.
        let tip = cuboid([35.5, -1.0, -1.0], [41.0, 9.0, 17.0], 0);
        let near = reopenscad_geom::boolean(part, &tip, reopenscad_geom::Op::Intersection).unwrap();
        eprintln!("  of it within 4.5 mm of the loaded end: {:.1} mm2 (cut faces of the measuring box do not hang)", shape::overhang_area(&near, [0.0, 0.0, 1.0], 45.0).0);
        out.push((bad, at35, r.compliance[0]));
    }
    // The rule removes a good part of what hangs flat (measured: 43 %; the rest is reported).
    assert!(out[1].0 < 0.7 * out[0].0, "{out:?}");
}

#[test]
fn keep_and_clear_shapes() {
    let m = cuboid([0.0; 3], [40.0, 8.0, 16.0], 0);
    let keep = cuboid([18.0, -1.0, 6.0], [22.0, 9.0, 10.0], 0);
    let clear = cuboid([28.0, -1.0, 0.0], [32.0, 9.0, 4.0], 0);
    let mut p = cantilever(&m, 0.45);
    p.keep = vec![keep.clone()];
    p.clear = vec![clear.clone()];
    p.max_iterations = 40;
    let r = lighten(&p).unwrap();
    assert_eq!(r.field.kept_in([18.5, 0.0, 6.5], [21.5, 8.0, 9.5]), Some(1.0));
    assert_eq!(r.field.kept_in([28.5, 0.0, 0.5], [31.5, 8.0, 3.5]), Some(0.0));
    // In the finished part: the keep shape whole, the clear shape empty.
    let part = r.mesh.as_ref().unwrap();
    part.validate().unwrap();
    let common = |a: &Mesh, b: &Mesh| reopenscad_geom::boolean(a, b, reopenscad_geom::Op::Intersection).unwrap().volume();
    let keep_in = cuboid([18.0, 0.0, 6.0], [22.0, 8.0, 10.0], 0);
    eprintln!("keep shape: {:.2} of {:.2} mm3 in the part; clear shape: {:.4} mm3 in the part; bodies {}", common(part, &keep_in), keep_in.volume(), common(part, &clear), r.bodies);
    assert!((common(part, &keep_in) / keep_in.volume() - 1.0).abs() < 1e-9);
    assert!(common(part, &clear).abs() < 1e-9);
    assert_eq!(r.bodies, 1);
}

#[test]
fn several_setups_and_a_mass_target() {
    let m = cuboid([0.0; 3], [30.0, 10.0, 10.0], 0);
    let pla = Material::builtin("PLA").unwrap();
    let solid_mass = pla.density * 1e-3 * 3000.0;
    let run = |combine: Combine| {
        let wall = || vec![fix("wall", bx([0.0; 3], [0.0, 10.0, 10.0]), [true; 3])];
        let end = || bx([30.0, 3.0, 3.0], [30.0, 7.0, 7.0]);
        let mut p = LightenProblem::new(&m, pla.clone(), Target::Mass(0.45 * solid_mass))
            .setup("down", wall(), vec![force("down", end(), [0.0, 0.0, -30.0])])
            .setup("side", wall(), vec![force("side", end(), [0.0, 10.0, 0.0])]);
        p.print = Some(Print::new(2, 30.0));
        p.grid = GridSize::Size(1.0);
        p.min_member = Some(4.0);
        p.max_iterations = 50;
        p.combine = combine;
        lighten(&p).unwrap()
    };
    let (sum, worst) = (run(Combine::Weighted), run(Combine::Worst));
    for (name, r) in [("weighted sum", &sum), ("worst case", &worst)] {
        for v in &r.verified {
            if let Err(e) = &v.report {
                eprintln!("verification of \"{}\": {e}", v.setup);
            }
        }
        let masses: Vec<f64> = r.verified.iter().map(|v| v.report.as_ref().map_or(f64::NAN, |x| x.solved.mass)).collect();
        eprintln!("{name}: compliance down {:.4}, side {:.4} N mm; volume {:.1} %; printed mass {:?} g against {:.2} g asked", r.compliance[0], r.compliance[1], 100.0 * r.volume / r.envelope_volume, masses, 0.45 * solid_mass);
        // Counted as solid the part meets the target; printed with infill it is lighter still.
        // (What walls against the outside needed comes on top, at most 5 % of the solid mass.)
        let extra = r.cleaned.added * solid_mass;
        assert!((0.0..=0.05).contains(&r.cleaned.added), "added {}", r.cleaned.added);
        assert!(pla.density * 1e-3 * r.volume <= 0.45 * solid_mass * 1.01 + extra);
        assert!(masses.iter().all(|x| x.is_nan() || *x <= 0.45 * solid_mass * 1.01 + extra), "{masses:?}");
    }
    // The worst case is no worse than under the weighted sum (2 % for the two runs' different paths).
    let top = |r: &LightenResult| r.compliance[0].max(r.compliance[1]);
    assert!(top(&worst) <= 1.02 * top(&sum), "{} against {}", top(&worst), top(&sum));
}

#[test]
fn reasons_cancel_and_resume() {
    let m = cuboid([0.0; 3], [40.0, 8.0, 16.0], 0);
    let e = lighten(&cantilever(&m, 0.02)).err().unwrap();
    eprintln!("{e}");
    assert!(matches!(e, LightenUnknown::TargetUnreachable { .. }));
    let mut p = cantilever(&m, 0.4);
    p.min_member = Some(2.0);
    let e = lighten(&p).err().unwrap();
    eprintln!("{e}");
    assert!(matches!(e, LightenUnknown::TooCoarse { .. }));
    let mut p = cantilever(&m, 0.4);
    p.setups[0].supports.clear();
    let e = lighten(&p).err().unwrap();
    eprintln!("{e}");
    assert!(matches!(e, LightenUnknown::Solve { .. }));
    let mut p = cantilever(&m, 0.4);
    p.cell_budget = 1000;
    let e = lighten(&p).err().unwrap();
    eprintln!("{e}");
    assert!(matches!(e, LightenUnknown::TooLarge { .. }));
    assert!(matches!(lighten(&LightenProblem::new(&m, Material::builtin("PLA").unwrap(), Target::Fraction(0.4))), Err(LightenUnknown::BadInput(_))));

    // Cancel at iteration 12, then continue from the file.
    let file = std::env::temp_dir().join(format!("reopenscad-lighten-test-{}.ckpt", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let stop = AtomicBool::new(false);
    let seen = AtomicUsize::new(0);
    let watch = |pr: LightenProgress| {
        seen.store(pr.iteration, Ordering::Relaxed);
        if pr.stage == "optimise" && pr.iteration == 12 {
            stop.store(true, Ordering::Relaxed);
        }
    };
    let mut p = cantilever(&m, 0.4);
    p.max_iterations = 30;
    p.suggest = true;
    let whole = lighten(&p).unwrap();
    p.checkpoint = Some(file.clone());
    p.progress = Some(&watch);
    p.cancel = Some(&stop);
    assert!(matches!(lighten(&p), Err(LightenUnknown::Cancelled)));
    assert_eq!(seen.load(Ordering::Relaxed), 12);
    assert!(file.exists());
    p.cancel = None;
    p.progress = None;
    let resumed = lighten(&p).unwrap();
    let _ = std::fs::remove_file(&file);
    let d = (resumed.compliance[0] / whole.compliance[0] - 1.0).abs();
    eprintln!("resumed: {} iterations run after the file (the whole run {}), compliance differs by {d:.2e}", resumed.history.len(), whole.history.len());
    assert_eq!(resumed.history.len(), 30 - 11);
    assert!(d < 1e-3);
}

/// The wall measure works on the surface itself: a pocket that leaves a
/// 0.5 mm side wall is found, a solid block and its square edges are not.
#[test]
fn thin_side_wall_is_measured_on_the_surface() {
    use reopenscad_geom::{boolean, Op};
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let block = cuboid([0.0; 3], [30.0, 20.0, 10.0], 0);
    let (solid, _) = thinnest_wall(&block, axes, 0.8, 2.4, &|_| false);
    assert!(solid >= 4.8 - 1e-9, "solid block: {solid}");
    let pocket = cuboid([5.0, 5.0, 3.0], [25.0, 19.5, 11.0], 0);
    let part = boolean(&block, &pocket, Op::Difference).unwrap();
    let (wall, at) = thinnest_wall(&part, axes, 0.8, 2.4, &|_| false);
    eprintln!("pocket 0.5 mm from the side: measured {wall:.2} mm at {at:?}");
    assert!((wall - 0.5).abs() <= 0.15, "wall {wall}");
    // Left out when the caller says the region is its own geometry.
    let (kept, _) = thinnest_wall(&part, axes, 0.8, 2.4, &|q| q[1] > 15.0);
    assert!(kept > 2.4, "{kept}");
}

/// A crank arm with a hub and a boss kept, a mirror plane along it and two
/// loads: the part is its own mirror image exactly, no wall of it is thinner
/// than asked (measured on the mesh), and the kept shapes are whole.
#[test]
fn arm_is_mirrored_and_no_wall_is_thin() {
    use reopenscad_geom::testkit::{extrude, prism, translate};
    use reopenscad_geom::{boolean, Op};
    let mut poly: Vec<[f64; 2]> = Vec::new();
    for k in 0..=24 {
        let a = (-90.0 + 180.0 * k as f64 / 24.0f64).to_radians();
        poly.push([55.0 + 10.5 * a.cos(), 10.5 * a.sin()]);
    }
    for k in 0..=24 {
        let a = (90.0 + 180.0 * k as f64 / 24.0f64).to_radians();
        poly.push([10.5 * a.cos(), 10.5 * a.sin()]);
    }
    let cut = |a: &Mesh, b: &Mesh| boolean(a, b, Op::Difference).unwrap();
    let mut m = extrude(&poly, 0.0, 12.0, 0);
    m = cut(&m, &translate(&prism(6, 4.734, 8.3, 0), [0.0, 0.0, -1.0]));
    m = cut(&m, &translate(&prism(24, 2.1, 14.0, 0), [55.0, 0.0, -1.0]));
    let hex = || vec![fix("hex", bx([-5.0, -5.0, 0.5], [5.0, 5.0, 7.3]), [true; 3])];
    let grip = || bx([51.0, -4.0, 0.5], [59.0, 4.0, 11.5]);
    let mut p = LightenProblem::new(&m, Material::builtin("PETG").unwrap(), Target::Fraction(0.6))
        .setup("turn", hex(), vec![force("hand", grip(), [0.0, 10.0, 0.0])])
        .setup("press", hex(), vec![force("hand", grip(), [0.0, 0.0, -10.0])]);
    p.print = Some(Print::new(4, 40.0));
    p.build_z = [0.0, 0.0, -1.0];
    p.overhang = Some(45.0);
    p.keep = vec![prism(48, 8.0, 12.0, 0), translate(&prism(48, 6.0, 12.0, 0), [55.0, 0.0, 0.0])];
    p.symmetry = vec![SymPlane { point: [0.0; 3], normal: [0.0, 1.0, 0.0] }];
    p.grid = GridSize::Size(1.0);
    p.min_member = Some(3.0);
    p.max_iterations = 40;
    p.threads = 2;
    p.verify = false;
    let r = lighten(&p).unwrap();
    let part = r.mesh.as_ref().unwrap();
    part.validate().unwrap();
    // Every vertex, mirrored, lies on the surface.
    let tris: Vec<[[f64; 3]; 3]> = part.tris.iter().map(|t| t.map(|i| part.verts[i as usize])).collect();
    let grid = reopenscad_structure::voxel::TriGrid::new(tris, vec![0; part.tris.len()], 1.0);
    let sym = part.verts.iter().map(|v| grid.nearest([v[0], -v[1], v[2]], 5.0)[0]).fold(0.0f64, f64::max);
    // The kept shapes are whole in the part; the part is inside the arm.
    let common = |a: &Mesh, b: &Mesh| boolean(a, b, Op::Intersection).unwrap().volume();
    let mut kept_lost = 0.0f64;
    for k in &p.keep {
        let k = boolean(k, &m, Op::Intersection).unwrap();
        kept_lost = kept_lost.max(k.volume() - common(&k, part));
    }
    let outside = part.volume() - common(part, &m);
    eprintln!(
        "arm: symmetry error {sym:.2e} mm, thinnest {:.2} mm at {:?} (3.00 asked), kept volume lost {kept_lost:.2e} mm3, outside the arm {outside:.2e} mm3, volume {:.1} %, warnings {:?}",
        r.thinnest_generated,
        r.thinnest_at,
        100.0 * r.volume / r.envelope_volume,
        r.warnings
    );
    assert!(sym < 1e-6, "the part is not its own mirror image: {sym} mm");
    // Within half a cell of what was asked (the old engine left 0.9 mm on the full-size arm).
    assert!(r.thinnest_generated >= 3.0 - 0.5, "a wall of {:.2} mm at {:?}, 3 mm was asked", r.thinnest_generated, r.thinnest_at);
    assert!(kept_lost < 1e-6 && outside < 1e-6);
    assert!((r.volume / r.envelope_volume - r.cleaned.added - 0.6).abs() < 0.03 && r.cleaned.added <= 0.05);
}
