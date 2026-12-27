//! One test per finding of a review that concerns this crate. Each failed before its fix.
use reopenscad_geom::testkit::cuboid;
use reopenscad_geom::Mesh;
use reopenscad_structure::testparts;
use reopenscad_structure::*;

fn face(lo: [f64; 3], hi: [f64; 3]) -> Region {
    Region::Box { lo, hi }
}

fn join(a: &Mesh, b: &Mesh) -> Mesh {
    let mut m = a.clone();
    let off = m.verts.len() as u32;
    m.verts.extend(b.verts.iter());
    m.tris.extend(b.tris.iter().map(|t| [t[0] + off, t[1] + off, t[2] + off]));
    m.src.extend(b.src.iter());
    m
}

/// Finding 1: shells thicker than six cells must not make the whole part solid.
#[test]
fn f1_hollow_print_stays_hollow_on_a_fine_grid() {
    let m = cuboid([0.0; 3], [8.0, 8.0, 8.0], 0);
    let mat = Material::builtin("PLA").unwrap();
    let pr = Print::new(4, 20.0);
    let core = (8.0 - 2.0 * pr.wall()).powi(2) * (8.0 - pr.top() - pr.bottom());
    let want = mat.density * 1e-3 * (512.0 - core + 0.2 * core);
    for h in [0.4, 0.25, 0.2] {
        let mut p = Problem::new(&m, mat.clone()).fix("floor", face([0.0; 3], [8.0, 8.0, 0.0])).force("top", face([0.0, 0.0, 8.0], [8.0, 8.0, 8.0]), [0.0, 0.0, -1.0]);
        p.print = Some(pr);
        let s = solve_on(&p, h).unwrap();
        let e = 100.0 * (s.mass / want - 1.0);
        eprintln!("grid {h}: wall {:.1} cells, mass {:.4} g against {want:.4} ({e:+.2} %)", pr.wall() / h, s.mass);
        assert!(e.abs() < 3.0, "grid {h}: mass {} against {want}", s.mass);
    }
}

/// Finding 2: when supports and load patches leave nothing to judge, the answer is unknown, never a pass.
#[test]
fn f2_nothing_judged_is_unknown() {
    let m = cuboid([0.0; 3], [4.0, 4.0, 4.0], 0);
    let mut p = Problem::new(&m, Material::builtin("AL6061-T6").unwrap()).fix("floor", face([0.0; 3], [4.0, 4.0, 0.0])).force("top", face([0.0, 0.0, 4.0], [4.0, 4.0, 4.0]), [0.0, 0.0, -100.0]);
    p.grid = GridSize::Size(1.0);
    match analyse(&p, &[]) {
        Ok(rep) => {
            eprintln!("safety {:?} verdict {:?}", rep.safety, rep.safe);
            assert!(matches!(rep.safe, Verdict::Unknown(_)), "nothing was judged, yet: {:?}", rep.safe);
        }
        Err(e) => {
            eprintln!("{e}");
            assert!(matches!(e, Unknown::NotJudged { .. }), "{e}");
        }
    }
    // No load at all is a different thing: nothing can break.
    let m2 = cuboid([0.0; 3], [20.0, 4.0, 4.0], 0);
    let mut p = Problem::new(&m2, Material::builtin("AL6061-T6").unwrap()).fix("wall", face([0.0; 3], [0.0, 4.0, 4.0]));
    p.grid = GridSize::Size(1.0);
    assert_eq!(analyse(&p, &[]).unwrap().safe, Verdict::Pass);
}

/// Finding 3: pushing along the print's Z must have a limit.
#[test]
fn f3_column_pressed_along_the_layers_stack() {
    let m = cuboid([0.0; 3], [10.0, 10.0, 30.0], 0);
    let mat = Material::builtin("PLA").unwrap();
    for sign in [-1.0, 1.0] {
        let mut p = Problem::new(&m, mat.clone()).fix("floor", face([0.0; 3], [10.0, 10.0, 0.0])).force("top", face([0.0, 0.0, 30.0], [10.0, 10.0, 30.0]), [0.0, 0.0, sign * 1000.0]);
        p.print = Some(Print::new(2, 100.0));
        let s = solve_on(&p, 1.0).unwrap();
        eprintln!("force {:+.0} N along Z: safety {:.2}, {}", sign * 1000.0, s.safety, s.mode.name());
        // 10 MPa: pulled, the layers part at 21 MPa; pushed, the tensile strength along the layers is the stand-in.
        let want = if sign > 0.0 { mat.s_z / 10.0 } else { mat.s_xy / 10.0 };
        assert!((s.safety / want - 1.0).abs() < 0.08, "safety {} against {want}", s.safety);
        assert_eq!(s.mode, if sign > 0.0 { Mode::BetweenLayers } else { Mode::Crushing });
    }
}

/// Finding 7: pieces that only share an edge are not joined, a slit narrower
/// than a cell is not glued shut, and cells without any stiffness are no path.
#[test]
fn f7_edges_slits_and_empty_infill() {
    let al = Material::builtin("AL6061-T6").unwrap();
    // Two blocks touching along one edge; only the first is held.
    let two = join(&cuboid([0.0; 3], [4.0, 4.0, 4.0], 0), &cuboid([4.0, 0.0, 4.0], [8.0, 4.0, 8.0], 0));
    let p = Problem::new(&two, al.clone()).fix("floor", face([0.0; 3], [4.0, 4.0, 0.0])).force("top", face([4.0, 0.0, 8.0], [8.0, 4.0, 8.0]), [0.0, 0.0, -10.0]);
    let e = solve_on(&p, 1.0).err().expect("an edge is no joint");
    eprintln!("{e}");
    assert!(matches!(e, Unknown::Disconnected { .. }), "{e}");
    // A cantilever sawn almost through by a 0.3 mm slit near its root. At
    // 1 mm cells the slit is inside one row of cells.
    let bar = cuboid([0.0; 3], [30.0, 6.0, 6.0], 0);
    let slit = cuboid([5.35, -1.0, 1.0], [5.65, 7.0, 7.0], 0);
    let sawn = reopenscad_geom::boolean(&bar, &slit, reopenscad_geom::Op::Difference).unwrap();
    let run = |m: &Mesh, h: f64| {
        let p = Problem::new(m, al.clone()).fix("wall", face([0.0; 3], [0.0, 6.0, 6.0])).force("tip", face([30.0, 0.0, 0.0], [30.0, 6.0, 6.0]), [0.0, 0.0, -10.0]);
        solve_on(&p, h)
    };
    let whole = run(&bar, 1.0).unwrap().max_deflection;
    match run(&sawn, 1.0) {
        // Either it says the slit is not resolved, or it must show the weakness.
        Err(e) => {
            eprintln!("{e}");
            assert!(matches!(e, Unknown::GapNotResolved { .. }), "{e}");
        }
        Ok(s) => {
            eprintln!("sawn {:.4} mm, whole {whole:.4} mm", s.max_deflection);
            assert!(s.max_deflection > 5.0 * whole, "the slit was glued shut: {} against {whole}", s.max_deflection);
        }
    }
    // Resolved (0.1 mm cells across a 0.3 mm slit would be dear; widen the slit instead).
    let slit = cuboid([5.0, -1.0, 1.0], [7.0, 7.0, 7.0], 0);
    let sawn = reopenscad_geom::boolean(&bar, &slit, reopenscad_geom::Op::Difference).unwrap();
    let s = run(&sawn, 0.5).unwrap();
    assert!(s.max_deflection > 5.0 * whole);
    // Walls only, no infill: the inside is empty, not a soft solid.
    let m = cuboid([0.0; 3], [10.0, 10.0, 10.0], 0);
    let pla = Material::builtin("PLA").unwrap();
    let mut p = Problem::new(&m, pla.clone()).fix("floor", face([0.0; 3], [10.0, 10.0, 0.0])).force("top", face([0.0, 0.0, 10.0], [10.0, 10.0, 10.0]), [0.0, 0.0, -10.0]);
    let pr = Print::new(2, 0.0);
    p.print = Some(pr);
    let s = solve_on(&p, 0.5).unwrap();
    let core = (10.0 - 2.0 * pr.wall()).powi(2) * (10.0 - pr.top() - pr.bottom());
    let want = pla.density * 1e-3 * (1000.0 - core);
    eprintln!("hollow box: {} cells, mass {:.3} g against {want:.3}", s.solid_cells, s.mass);
    assert!((s.mass / want - 1.0).abs() < 0.06);
    assert!(s.solid_cells < 8000 * 6 / 10);
}

/// Finding 8: the order supports are declared in changes nothing, a fix wins
/// over a rest on the same surface, and a tilted rest is refused.
#[test]
fn f8_support_order_and_tilt() {
    let m = cuboid([0.0; 3], [20.0, 10.0, 5.0], 0);
    let al = Material::builtin("AL6061-T6").unwrap();
    let floor = || face([0.0; 3], [20.0, 10.0, 0.0]);
    let fix = Support { name: "fix".into(), kind: SupportKind::Fix { region: floor(), axes: [true; 3] } };
    let rest = Support { name: "rest".into(), kind: SupportKind::Rest { region: floor() } };
    let mut out = Vec::new();
    for order in [[&fix, &rest], [&rest, &fix]] {
        // The load lifts: only the fix can hold it down.
        let mut p = Problem::new(&m, al.clone()).force("lift", face([0.0, 0.0, 5.0], [20.0, 10.0, 5.0]), [3.0, 0.0, 50.0]);
        p.supports = order.iter().map(|s| (*s).clone()).collect();
        let s = solve_on(&p, 1.0).unwrap();
        let r = s.reactions.iter().find(|r| r.name == "fix").unwrap();
        eprintln!("fix carries {:?}, rest {:?}", r.force, s.reactions.iter().find(|r| r.name == "rest").unwrap().force);
        assert!((r.force[2] + 50.0).abs() < 1e-3);
        out.push((s.fingerprint(), r.force));
    }
    assert_eq!(out[0], out[1]);
    // Two screw seats: listing them the other way round swaps their pulls, nothing else.
    let plate = cuboid([0.0; 3], [40.0, 10.0, 4.0], 0);
    let seats = [Seat { at: [8.0, 5.0, 4.0], out: [0.0, 0.0, 1.0] }, Seat { at: [14.0, 5.0, 4.0], out: [0.0, 0.0, 1.0] }];
    let mut pulls = Vec::new();
    for order in [[0, 1], [1, 0]] {
        let p = Problem::new(&plate, al.clone())
            .screw("screws", order.iter().map(|i| seats[*i]).collect(), 7.0, 3.0, None)
            .force("tip", face([40.0, 0.0, 0.0], [40.0, 10.0, 4.0]), [0.0, 0.0, 20.0]);
        let s = solve_on(&p, 1.0).unwrap();
        let r = &s.reactions[0];
        eprintln!("pulls {:?}, force {:?}", r.screw_pull, r.force);
        // Each node counted once: the seats' pulls and pushes add up to the support's force.
        assert!((r.force[2] + 20.0).abs() < 1e-3);
        pulls.push([r.screw_pull[order[0]], r.screw_pull[order[1]]]);
    }
    assert!((pulls[0][0] - pulls[1][0]).abs() < 1e-6 && (pulls[0][1] - pulls[1][1]).abs() < 1e-6, "{pulls:?}");
    // A wedge resting on its 15 degree slope.
    let wedge = reopenscad_geom::testkit::extrude(&[[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0 + 20.0 * 15f64.to_radians().tan()]], 0.0, 8.0, 0);
    let p = Problem::new(&wedge, al.clone())
        .rest("slope", Region::Near { points: vec![[10.0, 12.7, 4.0]], d: 6.0 })
        .fix("floor", face([0.0, 0.0, 0.0], [20.0, 0.0, 8.0]))
        .force("push", face([20.0, 0.0, 0.0], [20.0, 10.0, 8.0]), [-10.0, 0.0, 0.0]);
    let e = solve_on(&p, 1.0).err().expect("a tilted rest is not modelled");
    eprintln!("{e}");
    assert!(matches!(e, Unknown::BadInput(_)) && e.to_string().contains("tilted"));
}

/// Finding 14: fields, reactions, contact rounds and decisions are the same
/// bits on 1, 2, 3, 4 and 8 threads, on a part with screws and a push-only rest.
#[test]
fn f14_same_bits_for_any_thread_count() {
    let m = testparts::bracket(4.0);
    let mut seen: Option<(u64, Vec<u64>, usize, usize, u64, u64, String)> = None;
    for threads in [1, 2, 3, 4, 8] {
        let mut p = bracket_problem(&m, false, 196.0);
        p.threads = threads;
        p.grid = GridSize::Size(1.6);
        let rep = analyse(&p, &[Limit { quantity: Quantity::Deflection, sense: Sense::AtMost, limit: 5.0 }]).unwrap();
        let s = &rep.solved;
        let mut bits = Vec::new();
        for r in &s.reactions {
            bits.extend(r.force.iter().map(|x| x.to_bits()));
            bits.extend(r.screw_pull.iter().map(|x| x.to_bits()));
            bits.push(r.holding as u64);
        }
        let got = (s.fingerprint(), bits, s.stats.rounds, s.stats.iterations, rep.safety.lo.to_bits(), rep.deflection.hi.to_bits(), format!("{:?} {:?}", rep.safe, rep.limits[0].1));
        // Finding 11: the residual computed afresh, its sum and its moment are all small.
        assert!(s.stats.true_residual < 1e-6 && s.imbalance < 1e-6 && s.stats.moment_imbalance < 1e-6, "{:?}", s.stats);
        eprintln!("{threads} threads: {:016x}, {} rounds, {} iterations, {}", got.0, got.2, got.3, got.6);
        match &seen {
            None => seen = Some(got),
            Some(first) => assert_eq!(*first, got, "{threads} threads"),
        }
    }
}

fn bracket_problem<'a>(m: &'a reopenscad_geom::Mesh, glued: bool, load: f64) -> Problem<'a> {
    let mut p = Problem::new(m, Material::builtin("PETG").unwrap()).force("shelf", face([56.0, -8.0, 10.0], [66.0, 8.0, 10.0]), [0.0, 0.0, -load]);
    p.build_z = [0.0, 1.0, 0.0];
    p.print = Some(Print::new(3, 40.0));
    p.duration = Duration::Sustained;
    if glued {
        p.fix("glue", face([0.0, -8.0, -30.0], [0.0, 8.0, 30.0]))
    } else {
        let seats = vec![Seat { at: [6.0, 0.0, 22.0], out: [1.0, 0.0, 0.0] }, Seat { at: [6.0, 0.0, -22.0], out: [1.0, 0.0, 0.0] }];
        p.screw("screws", seats, 8.0, 4.5, Some(testparts::wall()))
    }
}

/// Front-end report: "too coarse" came and went with the grid (refused at
/// 1.25 mm, accepted at 1 and 2) because a convex edge next to a fillet read
/// as a thin wall. The bracket's thinnest wall is 5.75 mm (hole to edge).
#[test]
fn too_coarse_does_not_come_and_go() {
    let m = testparts::bracket(4.0);
    for h in [0.8, 1.0, 1.25, 1.6] {
        let mut p = bracket_problem(&m, false, 19.6);
        p.grid = GridSize::Size(h);
        let s = solve_on(&p, h).unwrap();
        eprintln!("grid {h}: thinnest loaded wall {:.2} mm at {:?}, {:.1} cells", s.thinnest_loaded_wall, s.thinnest_loaded_wall_at, s.thinnest_loaded_wall / h);
        // The reading may be low by a cell, and at a convex edge by sqrt(3), never by more.
        assert!(s.thinnest_loaded_wall >= (5.75 - h) / 3f64.sqrt() - 1e-9, "grid {h}: a {:.2} mm wall is reported, the thinnest is 5.75", s.thinnest_loaded_wall);
    }
}

/// Front-end requests: the coarse solve in the report, per-vertex fields and
/// their byte form, the sharp-corner flag, where reactions act, the cost
/// estimate, and the two kinds of empty selection.
#[test]
fn front_end_additions() {
    let m = testparts::bracket(4.0);
    let mut p = bracket_problem(&m, false, 19.6);
    p.grid = GridSize::Size(1.6);
    let est = estimate(&p, 1.6);
    let rep = analyse(&p, &[]).unwrap();
    assert!((rep.coarse.frame.h - rep.coarse_grid).abs() < 1e-12 && rep.coarse.solid_cells < rep.solved.solid_cells);
    eprintln!("estimate: {est:?}; solved cells {}, bytes {}", rep.solved.solid_cells, rep.solved.stats.bytes);
    assert!((est.cells as f64 / rep.solved.solid_cells as f64 - 1.0).abs() < 0.1 && est.push_only);
    // The estimate against the clock (printed, not asserted: the clock depends on the machine's load).
    if std::env::var_os("S1A_ESTIMATE").is_some() {
        let block = cuboid([0.0; 3], [40.0, 40.0, 40.0], 0);
        let mut bp = Problem::new(&block, Material::builtin("AL6061-T6").unwrap())
            .fix("base", Region::Box { lo: [0.0; 3], hi: [40.0, 40.0, 0.0] })
            .force("top", Region::Box { lo: [0.0, 0.0, 40.0], hi: [40.0, 40.0, 40.0] }, [10.0, 0.0, -100.0]);
        bp.grid = GridSize::Size(1.0);
        eprintln!("| case | grid | cells | estimate s | measured s (voxel + setup + solve + post) | ratio |");
        for (name, q, hs) in [("bracket, screws and rest", &p, [2.0, 1.25, 0.8, 0.5]), ("block, fixed", &bp, [2.0, 1.0, 0.63, 0.4])] {
            for h in hs {
                let e = estimate(q, h);
                let t = std::time::Instant::now();
                let s = solve_on(q, h).unwrap();
                let took = t.elapsed().as_secs_f64();
                eprintln!("| {name} | {h} | {} | {:.3} | {took:.3} ({:.3} + {:.3} + {:.3} + {:.3}) | {:.2} |", s.solid_cells, e.seconds, s.stats.voxel_s, s.stats.setup_s, s.stats.solve_s, s.stats.post_s, took / e.seconds);
            }
        }
    }
    // Per-vertex fields, in the mesh's own vertex order.
    let v = rep.solved.surface(&m);
    assert_eq!(v.len(), m.verts.len());
    let tip = (0..m.verts.len()).max_by(|a, b| m.verts[*a][0].total_cmp(&m.verts[*b][0])).unwrap();
    let want = rep.solved.displacement_at(m.verts[tip]).unwrap();
    assert!((v[tip].u[2] as f64 - want[2]).abs() < 1e-6 && v[tip].u[2] < 0.0);
    let top = v.iter().filter(|x| x.judged).map(|x| x.stress_use).fold(0.0f32, f32::max);
    eprintln!("largest stress use at a vertex {top:.3}, 1 / safety {:.3}", 1.0 / rep.solved.safety);
    assert!(top > 0.0 && top as f64 <= 1.0 / rep.solved.safety * 1.0001);
    assert!(v.iter().any(|x| !x.judged) && v.iter().all(|x| Mode::from_code(x.mode).is_some()));
    let bytes = surface_to_bytes(&v);
    assert_eq!(bytes.len(), 12 + 34 * v.len());
    assert_eq!(surface_to_bytes(&surface_from_bytes(&bytes).unwrap()), bytes);
    // Stress in MPa at every vertex of the part. It is weighed between the cell's nodes,
    // `stress_at` gives the nearest node's: near each other, not equal.
    assert!(v.iter().all(|x| x.known()));
    let worst = (0..v.len()).max_by(|a, b| v[*a].stress.total_cmp(&v[*b].stress)).unwrap();
    let at = rep.solved.stress_at(m.verts[worst]).unwrap();
    eprintln!("largest vertex stress {:.3} MPa (along layers {:.3}, across {:.3}, layer shear {:.3}) at {:?}", v[worst].stress, v[worst].along_layers, v[worst].across_layers, v[worst].layer_shear, m.verts[worst]);
    assert!((v[worst].stress as f64 - at.von_mises).abs() < 0.5 * at.von_mises, "{} against {}", v[worst].stress, at.von_mises);
    // A vertex far from the part has no value: NaN, not zero.
    let far = cuboid([500.0; 3], [501.0; 3], 0);
    let none = rep.solved.surface(&far);
    assert!(none.iter().all(|x| x.u[0].is_nan() && x.stress.is_nan() && x.stress_use.is_nan() && !x.judged && !x.known()));
    assert_eq!(surface_to_bytes(&surface_from_bytes(&surface_to_bytes(&none)).unwrap()), surface_to_bytes(&none));
    assert_eq!(bytes, surface_to_bytes(&rep.solved.surface(&m)));
    assert!(surface_from_bytes(&bytes[..bytes.len() - 1]).is_none());
    // Reactions act where the supports are: the screws on the plate's outer face, the rest on the wall face.
    let r = &rep.solved.reactions;
    eprintln!("{} at {:?}; {} at {:?}", r[0].name, r[0].at, r[1].name, r[1].at);
    assert!((r[0].at[0] - 6.0).abs() < 1.7 && r[0].at[2] > 0.0, "the top screw carries the pull");
    assert!(r[1].at[0].abs() < 1.7 && r[1].at[2] < 0.0, "the plate presses on the wall below the arm");
    // A filleted corner is not sharp; the same bracket without fillets is.
    assert!(!rep.solved.safety_at_sharp_corner);
    let sharp = testparts::bracket(0.0);
    let s = solve_on(&bracket_problem(&sharp, true, 19.6), 1.0).unwrap();
    eprintln!("sharp bracket: safety at {:?}, flag {}", s.safety_at, s.safety_at_sharp_corner);
    assert!(s.safety_at_sharp_corner);
    assert!(sharp_inner_corner(&sharp, [6.0, 0.0, 10.0], 1.0) && !sharp_inner_corner(&sharp, [66.0, 0.0, 10.0], 1.0));
    // Empty selections.
    let bar = cuboid([0.0; 3], [20.0, 4.0, 4.0], 0);
    let al = Material::builtin("AL6061-T6").unwrap();
    let base = || Problem::new(&bar, al.clone()).fix("wall", face([0.0; 3], [0.0, 4.0, 4.0]));
    let e = solve_on(&base().force("nowhere", face([30.0, 0.0, 0.0], [31.0, 4.0, 4.0]), [0.0, 0.0, -1.0]), 1.0).err().unwrap();
    assert!(matches!(e, Unknown::EmptyRegion { .. }), "{e}");
    let e = solve_on(&base().force("speck", face([20.0, 1.0, 1.0], [20.0, 1.04, 1.04]), [0.0, 0.0, -1.0]), 1.0).err().unwrap();
    eprintln!("{e}");
    assert!(matches!(e, Unknown::RegionLostAtGrid { .. }), "{e}");
}

/// A cell budget of usize::MAX (no limit, as lighten's design loop asks) must not overflow.
#[test]
fn unlimited_cell_budget_does_not_overflow() {
    let m = cuboid([0.0; 3], [10.0, 10.0, 30.0], 0);
    let mut p = Problem::new(&m, Material::builtin("AL6061-T6").unwrap()).fix("floor", face([0.0; 3], [10.0, 10.0, 0.0])).force("top", face([0.0, 0.0, 30.0], [10.0, 10.0, 30.0]), [0.0, 0.0, -100.0]);
    p.cell_budget = usize::MAX;
    assert!(solve_on(&p, 2.0).is_ok());
}

/// The stress on the surface is weighed between the grid nodes: along a line
/// on the surface it has no jumps, and nowhere is it above the largest node value.
#[test]
fn surface_stress_has_no_jumps() {
    let m = testparts::bracket(4.0);
    let mut p = bracket_problem(&m, false, 19.6);
    p.grid = GridSize::Size(1.0);
    let s = solve_on(&p, 1.0).unwrap();
    let all = s.surface(&m);
    let top = all.iter().filter(|x| x.judged).map(|x| x.stress_use).fold(0.0f32, f32::max);
    assert!(top > 0.0 && top as f64 <= 1.0 / s.safety * 1.0001, "top {top}, 1 / safety {}", 1.0 / s.safety);
    // Points 0.02 mm apart along every edge of the mesh.
    let (mut worst, mut lines, mut peak) = (0.0f32, 0, 0.0f32);
    for t in &m.tris {
        for e in 0..3 {
            let (a, b) = (m.verts[t[e] as usize], m.verts[t[(e + 1) % 3] as usize]);
            let len = (0..3).map(|k| (b[k] - a[k]).powi(2)).sum::<f64>().sqrt();
            let n = (len / 0.02).ceil().max(1.0) as usize;
            if n > 4000 {
                continue;
            }
            let mut line = m.clone();
            line.verts = (0..=n).map(|i| [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * i as f64 / n as f64)).collect();
            let v = s.surface(&line);
            for w in v.windows(2) {
                if w[0].stress_use.is_nan() || w[1].stress_use.is_nan() {
                    continue;
                }
                worst = worst.max((w[0].stress_use - w[1].stress_use).abs());
                peak = peak.max(w[0].stress_use);
            }
            lines += 1;
        }
    }
    eprintln!("{lines} lines, largest step between points 0.02 mm apart {worst:.5}, largest value {peak:.5}, largest at a judged vertex {top:.5}");
    assert!(lines > 100 && worst < 0.05 * peak, "a jump of {worst} between neighbouring points, peak {peak}");
    assert!(peak as f64 <= 1.0 / s.mount_zone_safety.min(s.safety) * 1.0001);
}
