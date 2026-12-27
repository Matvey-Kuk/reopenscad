//! Fast checks against hand formulas. Run with --release.
use reopenscad_geom::testkit::cuboid;
use reopenscad_structure::testparts;
use reopenscad_structure::*;

fn pct(got: f64, want: f64) -> f64 {
    100.0 * (got / want - 1.0)
}

fn near(what: &str, got: f64, want: f64, tol_pct: f64) {
    let e = pct(got, want);
    eprintln!("{what}: {got:.5} against {want:.5} ({e:+.2} %)");
    assert!(e.abs() <= tol_pct, "{what}: {got} against {want}: {e:+.2} % is over {tol_pct} %");
}

fn face(lo: [f64; 3], hi: [f64; 3]) -> Region {
    Region::Box { lo, hi }
}

fn solid_pla() -> Option<Print> {
    Some(Print::new(2, 100.0))
}

#[test]
fn printed_cantilever_flat_and_upright() {
    let (l, b, t, f) = (60.0f64, 10.0f64, 6.0f64, 10.0f64);
    let m = cuboid([0.0; 3], [l, b, t], 0);
    let mat = Material::builtin("PLA").unwrap();
    let i = b * t * t * t / 12.0;
    let mut safety = [0.0; 2];
    for (k, (bz, e, mode)) in [([0.0, 0.0, 1.0], mat.e_xy, Mode::AlongLayers), ([1.0, 0.0, 0.0], mat.e_z, Mode::BetweenLayers)].into_iter().enumerate() {
        let mut p = Problem::new(&m, mat.clone()).fix("wall", face([0.0; 3], [0.0, b, t])).force("tip", face([l, 0.0, 0.0], [l, b, t]), [0.0, 0.0, -f]);
        p.build_z = bz;
        p.print = solid_pla();
        let s = solve_on(&p, 1.0).unwrap();
        let theory = f * l.powi(3) / (3.0 * e * i) + 1.2 * f * l / (mat.g_z * b * t);
        near("cantilever deflection", -s.displacement_at([l, b / 2.0, t / 2.0]).unwrap()[2], theory, 4.0);
        // Bending stress on the top face half way along.
        let st = s.stress_at([30.0, 5.0, t]).unwrap();
        let sigma = f * 30.0 * (t / 2.0) / i;
        near("stress along the beam", if k == 0 { st.along_layers } else { st.across_layers }, sigma, 6.0);
        assert_eq!(s.mode, mode);
        assert!(s.imbalance < 1e-6);
        near("reaction", s.reactions[0].force[2], f, 1e-4);
        safety[k] = s.safety;
    }
    // Upright, the same stress pulls the layers apart: 21 MPa against 35.
    near("upright / flat safety", safety[1] / safety[0], mat.s_z / mat.s_xy, 6.0);
}

#[test]
fn three_point_bending_flat_and_upright() {
    let (b, t, f, span) = (10.0f64, 6.0f64, 20.0f64, 70.0f64);
    let m = cuboid([0.0; 3], [80.0, b, t], 0);
    let mat = Material::builtin("PLA").unwrap();
    let i = b * t * t * t / 12.0;
    for (bz, e, s_lim, mode) in [([0.0, 0.0, 1.0], mat.e_xy, mat.s_xy, Mode::AlongLayers), ([1.0, 0.0, 0.0], mat.e_z, mat.s_z, Mode::BetweenLayers)] {
        let left = face([4.5, 0.0, 0.0], [5.5, b, 0.0]);
        let mut p = Problem::new(&m, mat.clone())
            .rest("left", left.clone())
            .rest("right", face([74.5, 0.0, 0.0], [75.5, b, 0.0]))
            .force("press", face([39.5, 0.0, t], [40.5, b, t]), [0.0, 0.0, -f]);
        p.supports.push(Support { name: "no slide".into(), kind: SupportKind::Fix { region: left, axes: [true, true, false] } });
        p.build_z = bz;
        p.print = solid_pla();
        let s = solve_on(&p, 1.0).unwrap();
        let theory = f * span.powi(3) / (48.0 * e * i) + 1.2 * f * span / (4.0 * mat.g_z * b * t);
        let mid = -s.displacement_at([40.0, 5.0, 0.0]).unwrap()[2];
        near("three-point deflection", mid, theory, 6.0);
        near("left reaction", s.reactions[0].force[2], f / 2.0, 2.0);
        near("right reaction", s.reactions[1].force[2], f / 2.0, 2.0);
        assert!(s.imbalance < 1e-6);
        let sigma = 1.5 * f * span / (b * t * t);
        near("safety", s.safety, s_lim / sigma, 10.0);
        assert_eq!(s.mode, mode);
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

/// The trap of the design review: an arm glued to the wall looks safer than
/// the same arm on two screws. The screws must show their pull.
#[test]
fn bracket_on_screws_is_not_a_glued_arm() {
    let m = testparts::bracket(4.0);
    let load = 19.6;
    let screwed = solve_on(&bracket_problem(&m, false, load), 1.0).unwrap();
    let glued = solve_on(&bracket_problem(&m, true, load), 1.0).unwrap();
    let r = &screwed.reactions[0];
    eprintln!("screws: pull {:?} N, seat {:?} MPa, force {:?}; rest {:?} holding {}/{}", r.screw_pull, r.seat_pressure, r.force, screwed.reactions[1].force, screwed.reactions[1].holding, screwed.reactions[1].nodes);
    eprintln!("safety on screws {:.2} ({}), glued {:.2} ({}); sag {:.3} against {:.3}; rounds {}", screwed.safety, screwed.mode.name(), glued.safety, glued.mode.name(), screwed.max_deflection, glued.max_deflection, screwed.stats.rounds);
    // The load's moment about the wall is 19.6 N x 61 mm. The wall can only
    // push, so the top screw pulls: between a pivot at the plate's lower edge
    // (arm 52 mm) and one at the arm's upper edge (arm 12 mm).
    let moment = load * 61.0;
    assert!(r.screw_pull[0] > moment / 52.0 && r.screw_pull[0] < moment / 12.0, "top screw pull {}", r.screw_pull[0]);
    assert!(r.screw_pull[0] > 3.0 * r.screw_pull[1]);
    // The screws carry the whole shear; the wall pushes back what the screws pull.
    near("screw shear", r.force[2], load, 1e-3);
    let push = screwed.reactions[1].force[0];
    assert!(push > 0.0);
    near("wall push against screw pull", push, -r.force[0], 1e-3);
    assert!(screwed.reactions[1].holding < screwed.reactions[1].nodes, "part of the plate must lift off the wall");
    assert!(screwed.imbalance < 1e-6 && glued.imbalance < 1e-6);
    // Glue hides it: stiffer and safer.
    assert!(glued.safety > 1.15 * screwed.safety, "glued {} screwed {}", glued.safety, screwed.safety);
    assert!(glued.max_deflection < 0.8 * screwed.max_deflection);
    // Ten times the load must fail the default safety factor of 2.
    let mut over = bracket_problem(&m, false, 10.0 * load);
    over.grid = GridSize::Size(1.0);
    let rep = analyse(&over, &[]).unwrap();
    eprintln!("overloaded: safety {:.2} [{:.2}, {:.2}], {:?}", rep.safety.value, rep.safety.lo, rep.safety.hi, rep.safe);
    assert_eq!(rep.safe, Verdict::Fail);
}

#[test]
fn plate_with_hole_stress_peak() {
    let (l, w, t, d, f) = (60.0f64, 20.0f64, 2.0f64, 5.0f64, 1000.0f64);
    let m = testparts::plate_with_hole(l, w, t, d, 48);
    let mat = Material::builtin("AL6061-T6").unwrap();
    let p = Problem::new(&m, mat.clone()).fix("grip", face([0.0; 3], [0.0, w, t])).force("pull", face([l, 0.0, 0.0], [l, w, t]), [f, 0.0, 0.0]);
    // Howland's factor on the net section for a hole in a strip.
    let x = 1.0 - d / w;
    let ktn = 2.0 + 0.284 * x - 0.6 * x * x + 1.32 * x * x * x;
    let peak = ktn * f / ((w - d) * t);
    for (h, tol) in [(0.5, 10.0), (0.4, 10.0)] {
        let s = solve_on(&p, h).unwrap();
        near(&format!("hole peak stress at grid {h}"), mat.s_xy / s.safety, peak, tol);
        assert_eq!(s.mode, Mode::Yield);
        let at = s.safety_at;
        assert!((at[0] - 30.0).abs() < 1.5 && ((at[1] - 10.0).abs() - 2.5).abs() < 1.0, "peak at {at:?}");
    }
}

#[test]
fn round_bar_in_torsion() {
    let (r, l, tq) = (5.0f64, 30.0f64, 5000.0f64);
    let m = testparts::bar(r, l, 48);
    let mat = Material::builtin("AL6061-T6").unwrap();
    let (bottom, top) = (face([-r, -r, 0.0], [r, r, 0.0]), face([-r, -r, l], [r, r, l]));
    let p = Problem::new(&m, mat.clone()).fix("grip", bottom.clone()).torque("twist", top.clone(), [0.0, 0.0, tq]);
    let s = solve_on(&p, 0.5).unwrap();
    let g = mat.e_xy / (2.0 * (1.0 + mat.nu));
    let j = std::f64::consts::PI * r.powi(4) / 2.0;
    near("twist angle", s.bend_angle(&top, &bottom).unwrap(), (tq * l / (g * j)).to_degrees(), 4.0);
    near("shear at the surface", s.stress_at([r, 0.0, 15.0]).unwrap().von_mises, 3f64.sqrt() * tq * r / j, 8.0);
    assert!(s.imbalance < 1e-6);
    // A pure moment: no net force.
    assert!(s.applied.iter().all(|x| x.abs() < 1e-9));
}

#[test]
fn thick_tube_under_pressure() {
    let (ri, ro, l, pr) = (5.0f64, 10.0f64, 6.0f64, 10.0f64);
    let m = testparts::tube(ri, ro, l, 64);
    let mat = Material::builtin("AL6061-T6").unwrap();
    let mut p = Problem::new(&m, mat.clone()).pressure("inside", face([-ri - 0.01, -ri - 0.01, 0.01], [ri + 0.01, ri + 0.01, l - 0.01]), pr);
    let pin = |name: &str, at: [f64; 3], axes: [bool; 3]| Support { name: name.into(), kind: SupportKind::Fix { region: Region::Near { points: vec![at], d: 0.8 }, axes } };
    p.supports.push(Support { name: "floor".into(), kind: SupportKind::Fix { region: face([-ro, -ro, 0.0], [ro, ro, 0.0]), axes: [false, false, true] } });
    p.supports.push(pin("x1", [0.0, ro, 0.0], [true, false, false]));
    p.supports.push(pin("x2", [0.0, -ro, 0.0], [true, false, false]));
    p.supports.push(pin("y", [ro, 0.0, 0.0], [false, true, false]));
    let s = solve_on(&p, 0.5).unwrap();
    // Lame, open ends: hoop p (ro2 + ri2) / (ro2 - ri2) and radial -p at the bore.
    let hoop = pr * (ro * ro + ri * ri) / (ro * ro - ri * ri);
    let vm = (hoop * hoop + pr * pr + hoop * pr).sqrt();
    near("von Mises at the bore", mat.s_xy / s.safety, vm, 10.0);
    let grow = 2.0 * pr * ri * ri * ro / (mat.e_xy * (ro * ro - ri * ri));
    near("outer radius grows", s.displacement_at([ro, 0.0, 3.0]).unwrap()[0], grow, 5.0);
    assert!(s.imbalance < 1e-6);
}

#[test]
fn shell_and_infill_beam_against_sandwich_theory() {
    let (l, b, t, f) = (80.0f64, 12.0f64, 8.0f64, 10.0f64);
    let m = cuboid([0.0; 3], [l, b, t], 0);
    let mat = Material::builtin("PLA").unwrap();
    let pr = Print::new(2, 20.0);
    let mut p = Problem::new(&m, mat.clone()).fix("wall", face([0.0; 3], [0.0, b, t])).force("tip", face([l, 0.0, 0.0], [l, b, t]), [0.0, 0.0, -f]);
    p.print = Some(pr);
    let s = solve_on(&p, 0.5).unwrap();
    let (bc, tc) = (b - 2.0 * pr.wall(), t - pr.top() - pr.bottom());
    let r2 = 0.04;
    let ei = mat.e_xy * ((b * t.powi(3) - bc * tc.powi(3)) / 12.0 + r2 * bc * tc.powi(3) / 12.0);
    // Shear goes through the two side walls and the soft core.
    let ga = mat.g_z * (2.0 * pr.wall() * t + r2 * bc * tc);
    let theory = f * l.powi(3) / (3.0 * ei) + f * l / ga;
    let got = -s.displacement_at([l, b / 2.0, t / 2.0]).unwrap()[2];
    near("sandwich deflection", got, theory, 8.0);
    let solid = f * l.powi(3) / (3.0 * mat.e_xy * b * t.powi(3) / 12.0);
    assert!(got > 1.5 * solid, "infill must soften the beam");
    let core = (l - 2.0 * pr.wall()) * bc * tc;
    near("mass", s.mass, mat.density * 1e-3 * (l * b * t - core + 0.2 * core), 3.0);
}

#[test]
fn infill_scales_stiffness_and_strength() {
    let m = cuboid([0.0; 3], [10.0, 10.0, 20.0], 0);
    let mat = Material::builtin("PLA").unwrap();
    let mut out = Vec::new();
    for infill in [100.0, 50.0] {
        let mut pr = Print::new(0, infill);
        pr.top_layers = Some(0);
        pr.bottom_layers = Some(0);
        let mut p = Problem::new(&m, mat.clone()).force("pull", face([0.0, 0.0, 20.0], [10.0, 10.0, 20.0]), [0.0, 0.0, 100.0]);
        p.print = Some(pr);
        let pin = |name: &str, at: [f64; 3], axes: [bool; 3]| Support { name: name.into(), kind: SupportKind::Fix { region: Region::Near { points: vec![at], d: 0.6 }, axes } };
        p.supports.push(Support { name: "floor".into(), kind: SupportKind::Fix { region: face([0.0; 3], [10.0, 10.0, 0.0]), axes: [false, false, true] } });
        p.supports.push(pin("corner", [0.0, 0.0, 0.0], [true, true, false]));
        p.supports.push(pin("turn", [10.0, 0.0, 0.0], [false, true, false]));
        let s = solve_on(&p, 1.0).unwrap();
        let r: f64 = infill / 100.0;
        near("stretch", s.displacement_at([5.0, 5.0, 20.0]).unwrap()[2], 100.0 * 20.0 / (100.0 * mat.e_z * r * r), 0.5);
        near("safety", s.safety, mat.s_z * r.powf(1.5) / 1.0, 1.5);
        assert_eq!(s.mode, Mode::BetweenLayers);
        near("mass", s.mass, 2000.0 * mat.density * 1e-3 * r, 1e-6);
        out.push(s.safety);
    }
    assert!(out[1] < out[0]);
}

#[test]
fn self_weight() {
    let (l, b, t) = (60.0f64, 10.0f64, 6.0f64);
    let m = cuboid([0.0; 3], [l, b, t], 0);
    let mat = Material::builtin("AL6061-T6").unwrap();
    let g = 9.80665;
    let p = Problem::new(&m, mat.clone()).fix("wall", face([0.0; 3], [0.0, b, t])).gravity([0.0, 0.0, -g]);
    let s = solve_on(&p, 1.0).unwrap();
    near("mass", s.mass, l * b * t * 2.70e-3, 1e-9);
    near("weight carried", s.reactions[0].force[2], s.mass * 1e-3 * g, 1e-5);
    let w = 2.70e-6 * g * b * t;
    let shear_g = mat.e_xy / (2.0 * (1.0 + mat.nu));
    let theory = w * l.powi(4) / (8.0 * mat.e_xy * b * t.powi(3) / 12.0) + 1.2 * w * l * l / (2.0 * shear_g * b * t);
    near("sag under own weight", -s.displacement_at([l, b / 2.0, t / 2.0]).unwrap()[2], theory, 4.0);
    assert!(s.imbalance < 1e-6);
}

#[test]
fn duration_and_layer_height() {
    let (l, b, t) = (60.0f64, 10.0f64, 6.0f64);
    let m = cuboid([0.0; 3], [l, b, t], 0);
    let run = |name: &str, d: Duration, layer: f64| {
        let mut p = Problem::new(&m, Material::builtin(name).unwrap()).fix("wall", face([0.0; 3], [0.0, b, t])).force("tip", face([l, 0.0, 0.0], [l, b, t]), [0.0, 0.0, -5.0]);
        let mut pr = Print::new(2, 100.0);
        pr.layer_height = layer;
        p.print = Some(pr);
        p.duration = d;
        solve_on(&p, 1.5)
    };
    let short = run("PETG", Duration::Short, 0.2).unwrap();
    let long = run("PETG", Duration::Sustained, 0.2).unwrap();
    let cyc = run("PETG", Duration::Cyclic, 0.2).unwrap();
    near("sustained sag", long.max_deflection / short.max_deflection, 2.0, 1e-4);
    near("sustained safety", long.safety / short.safety, 0.4, 1e-4);
    near("cyclic sag", cyc.max_deflection / short.max_deflection, 1.0, 1e-4);
    near("cyclic safety", cyc.safety / short.safety, 0.2, 1e-4);
    assert_eq!(long.duration_factors, (0.4, 0.5));
    let thick = run("PETG", Duration::Short, 0.3).unwrap();
    near("0.3 mm layers, along layers", thick.safety / short.safety, 0.95, 1e-4);
    let al = run("AL6061-T6", Duration::Short, 0.2).unwrap();
    near("aluminium, sustained", run("AL6061-T6", Duration::Sustained, 0.2).unwrap().safety / al.safety, 1.0, 1e-9);
    near("aluminium, cyclic", run("AL6061-T6", Duration::Cyclic, 0.2).unwrap().safety / al.safety, 2.0 * 96.5 / 276.0, 1e-9);
    assert!(matches!(run("ALSI10MG", Duration::Cyclic, 0.2), Err(Unknown::NoFatigueNumber { .. })));
}

#[test]
fn rubber_beyond_its_range_is_unknown() {
    let m = cuboid([0.0; 3], [20.0, 20.0, 4.0], 0);
    let mat = Material::builtin("TPU95A").unwrap();
    let run = |force: f64| {
        let mut p = Problem::new(&m, mat.clone()).fix("floor", face([0.0; 3], [20.0, 20.0, 0.0])).force("pull", face([0.0, 0.0, 4.0], [20.0, 20.0, 4.0]), [0.0, 0.0, force]);
        p.print = Some(Print::new(2, 100.0));
        solve_on(&p, 0.5)
    };
    // Stress / E_z: 1 %, 7 %, 20 % stretch.
    let ok = run(0.01 * mat.e_z * 400.0).unwrap();
    assert!(!ok.warnings.iter().any(|w| w.contains("stretches")), "{:?}", ok.warnings);
    let warn = run(0.07 * mat.e_z * 400.0).unwrap();
    eprintln!("strain {:.3}: {:?}", warn.max_strain, warn.warnings);
    assert!(warn.warnings.iter().any(|w| w.contains("stretches")));
    let e = run(0.20 * mat.e_z * 400.0).err().unwrap();
    eprintln!("{e}");
    assert!(matches!(e, Unknown::OutsideValidRange { .. }));
    assert!(e.to_string().contains("outside the valid range"));
}

#[test]
fn real_mesh_two_grids_any_thread_count() {
    let m = testparts::bracket(4.0);
    let mut prints = Vec::new();
    for threads in [1, 3, 8] {
        let mut p = bracket_problem(&m, false, 19.6);
        p.threads = threads;
        prints.push(solve_on(&p, 1.25).unwrap().fingerprint());
    }
    assert!(prints.iter().all(|x| *x == prints[0]), "{prints:x?}");
    let a = solve_on(&bracket_problem(&m, true, 19.6), 1.25).unwrap();
    let b = solve_on(&bracket_problem(&m, true, 19.6), 0.8).unwrap();
    near("volume", b.volume, m.volume(), 0.5);
    near("sag on two grids", a.max_deflection, b.max_deflection, 5.0);
    near("safety on two grids", a.safety, b.safety, 20.0);
}

#[test]
fn reasons_for_no_answer() {
    let m = cuboid([0.0; 3], [20.0, 10.0, 5.0], 0);
    let al = Material::builtin("AL6061-T6").unwrap();
    let tip = || face([20.0, 0.0, 0.0], [20.0, 10.0, 5.0]);
    let wall = || face([0.0; 3], [0.0, 10.0, 5.0]);
    let base = || Problem::new(&m, al.clone()).force("tip", tip(), [0.0, 0.0, -10.0]);
    let show = |r: Result<Solved, Unknown>| {
        let e = r.err().expect("must be unknown");
        eprintln!("{e}");
        e
    };
    // No support at all.
    assert!(matches!(show(solve_on(&base(), 1.0)), Unknown::NotHeld { .. }));
    // Held along z only: it can slide.
    let mut p = base();
    p.supports.push(Support { name: "floor".into(), kind: SupportKind::Fix { region: face([0.0; 3], [20.0, 10.0, 0.0]), axes: [false, false, true] } });
    let e = show(solve_on(&p, 1.0));
    assert!(e.to_string().contains("free to"), "{e}");
    // A rest the load lifts the part off.
    let p = Problem::new(&m, al.clone()).rest("floor", face([0.0; 3], [20.0, 10.0, 0.0])).force("lift", face([0.0, 0.0, 5.0], [20.0, 10.0, 5.0]), [0.0, 0.0, 10.0]);
    assert!(matches!(show(solve_on(&p, 1.0)), Unknown::NotHeld { .. }));
    // A printed material without print settings.
    let p = Problem::new(&m, Material::builtin("PLA").unwrap()).fix("wall", wall()).force("tip", tip(), [0.0, 0.0, -1.0]);
    assert!(matches!(show(solve_on(&p, 1.0)), Unknown::NoPrintSettings { .. }));
    // A support that selects nothing.
    let p = base().fix("nowhere", face([50.0; 3], [60.0; 3]));
    assert_eq!(show(solve_on(&p, 1.0)), Unknown::EmptyRegion { name: "nowhere".into() });
    // Two bodies, one of them held.
    let two = {
        let mut a = m.clone();
        let b = cuboid([30.0, 0.0, 0.0], [40.0, 10.0, 5.0], 0);
        let off = a.verts.len() as u32;
        a.verts.extend(b.verts.iter());
        a.tris.extend(b.tris.iter().map(|t| [t[0] + off, t[1] + off, t[2] + off]));
        a.src.extend(b.src.iter());
        a
    };
    let p = Problem::new(&two, al.clone()).fix("wall", wall()).force("tip", tip(), [0.0, 0.0, -10.0]);
    assert!(matches!(show(solve_on(&p, 1.0)), Unknown::Disconnected { pieces: 2, .. }));
    // Too few iterations allowed.
    let mut p = base().fix("wall", wall());
    p.max_iterations = 1;
    assert!(matches!(show(solve_on(&p, 0.5)), Unknown::NotConverged { iterations: 1, .. }));
    // Stopped from outside, and progress is reported.
    let stop = std::sync::atomic::AtomicBool::new(false);
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let watch = |pg: Progress| {
        calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if pg.iteration >= 2 {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    };
    let mut p = base().fix("wall", wall());
    p.progress = Some(&watch);
    p.cancel = Some(&stop);
    assert_eq!(show(solve_on(&p, 0.5)), Unknown::Cancelled);
    assert!(calls.load(std::sync::atomic::Ordering::Relaxed) >= 3);
    // An inside-out solid.
    let mut bad = m.clone();
    for t in &mut bad.tris {
        t.swap(1, 2);
    }
    let p = Problem::new(&bad, al.clone()).fix("wall", wall());
    assert!(matches!(show(solve_on(&p, 1.0)), Unknown::BadInput(_)));
    // A material that is not one.
    let mut odd = al.clone();
    odd.nu = 0.7;
    let p = Problem::new(&m, odd).fix("wall", wall());
    assert!(matches!(show(solve_on(&p, 1.0)), Unknown::BadInput(_)));
}

#[test]
fn bands_and_decisions() {
    let (l, b, t, f) = (60.0f64, 10.0f64, 6.0f64, 100.0f64);
    let m = cuboid([0.0; 3], [l, b, t], 0);
    let mat = Material::builtin("AL6061-T6").unwrap();
    let mut p = Problem::new(&m, mat.clone()).fix("wall", face([0.0; 3], [0.0, b, t])).force("tip", face([l, 0.0, 0.0], [l, b, t]), [0.0, 0.0, -f]);
    p.grid = GridSize::Size(1.0);
    let g = mat.e_xy / (2.0 * (1.0 + mat.nu));
    let theory = f * l.powi(3) / (3.0 * mat.e_xy * b * t.powi(3) / 12.0) + 1.2 * f * l / (g * b * t);
    let lim = |x: f64| Limit { quantity: Quantity::Deflection, sense: Sense::AtMost, limit: x };
    let tipq = |x: f64| Limit { quantity: Quantity::DisplacementAt([l, b / 2.0, t / 2.0]), sense: Sense::AtMost, limit: x };
    let rep = analyse(&p, &[lim(1.5 * theory), lim(0.5 * theory), lim(theory), tipq(2.0 * theory)]).unwrap();
    eprintln!("deflection {:.4} [{:.4}, {:.4}] theory {theory:.4}; safety {:.2} [{:.2}, {:.2}] grids {} / {} refined {}", rep.deflection.value, rep.deflection.lo, rep.deflection.hi, rep.safety.value, rep.safety.lo, rep.safety.hi, rep.grid, rep.coarse_grid, rep.refined);
    assert!(rep.deflection.lo <= theory && theory <= rep.deflection.hi);
    assert_eq!(rep.limits[0].1, Verdict::Pass);
    assert_eq!(rep.limits[1].1, Verdict::Fail);
    // The limit sits on the value: refined once, then too close to call.
    assert!(rep.refined);
    assert_eq!(rep.grid, 0.63);
    assert!(matches!(&rep.limits[2].1, Verdict::Unknown(Unknown::TooClose { .. })), "{:?}", rep.limits[2].1);
    assert_eq!(rep.limits[3].1, Verdict::Pass);
    // Stress at the judged place two cells from the wall: about 100 MPa, yield 276.
    assert_eq!(rep.safe, Verdict::Pass);
    assert!(rep.safety.lo < 2.76 && rep.safety.hi > 2.76);
    // A point that is not on the part cannot be read.
    let rep = analyse(&p, &[Limit { quantity: Quantity::DisplacementAt([500.0, 0.0, 0.0]), sense: Sense::AtMost, limit: 1.0 }]).unwrap();
    assert!(matches!(&rep.limits[0].1, Verdict::Unknown(Unknown::BadInput(_))));
    // The decision rule itself.
    let v = Banded { value: 1.0, lo: 0.9, hi: 1.1 };
    assert_eq!(decide(&v, Sense::AtMost, 1.2), Some(true));
    assert_eq!(decide(&v, Sense::AtMost, 0.8), Some(false));
    assert_eq!(decide(&v, Sense::AtMost, 1.0), None);
    assert_eq!(decide(&v, Sense::AtLeast, 0.8), Some(true));
    assert_eq!(decide(&v, Sense::AtLeast, 1.2), Some(false));
    assert_eq!(decide(&v, Sense::AtLeast, 1.05), None);
    assert_eq!(grid_series(0.5, 0), 0.5);
    assert_eq!(grid_series(0.55, 0), 0.5);
    assert_eq!(grid_series(0.5, 2), 0.8);
    assert_eq!(grid_series(0.5, -2), 0.32);
    assert_eq!(grid_series(1.0, -1), 0.8);
    assert_eq!(grid_series(8.0, 1), 10.0);
}

#[test]
fn thin_walls_need_a_finer_grid() {
    // A 1 mm plate at grid 0.5 mm: two cells through the loaded wall.
    let m = cuboid([0.0; 3], [30.0, 12.0, 1.0], 0);
    let mat = Material::builtin("AL6061-T6").unwrap();
    let mut p = Problem::new(&m, mat).fix("wall", face([0.0; 3], [0.0, 12.0, 1.0])).force("tip", face([30.0, 0.0, 0.0], [30.0, 12.0, 1.0]), [0.0, 0.0, -1.0]);
    p.grid = GridSize::Size(0.5);
    let e = analyse(&p, &[]).err().unwrap();
    eprintln!("{e}");
    match e {
        Unknown::TooCoarse { wall, cells, grid, try_grid, .. } => {
            assert!((wall - 1.0).abs() < 0.26 && cells < 3.0 && grid == 0.5);
            assert_eq!(try_grid, Some(0.25));
        }
        e => panic!("{e}"),
    }
    // At 0.25 mm it has four cells and an answer.
    p.grid = GridSize::Size(0.25);
    let rep = analyse(&p, &[]).unwrap();
    near("cells through the wall", rep.cells_through_wall, 4.0, 15.0);
    // The automatic grid finds that size by itself, from a coarse first solve.
    p.grid = GridSize::Auto;
    p.cell_budget = 60_000;
    let rep = analyse(&p, &[]).unwrap();
    eprintln!("auto grid {} ({} cells), {:.1} cells through the wall", rep.grid, rep.solved.solid_cells, rep.cells_through_wall);
    assert!(rep.cells_through_wall >= 3.0);
    // With a budget too small for any such grid: unknown, and it says why.
    p.cell_budget = 2_000;
    let e = analyse(&p, &[]).err().unwrap();
    eprintln!("{e}");
    assert!(matches!(e, Unknown::TooCoarse { try_grid: None, .. }), "{e}");
}

#[test]
fn resins_are_solid_and_the_same_in_every_direction() {
    // Every built-in resolves, under its shown name and written loosely.
    let names = Material::resin_names();
    assert_eq!(names.len(), RESINS.len());
    for want in ["Alpha Grey", "Alpha White", "Alpha Black", "Alpha Clear", "Alpha Model", "Alpha Fast"] {
        assert!(names.contains(&want), "{want}");
        assert!(names.contains(&format!("{want} Max Cure").as_str()), "{want} Max Cure");
    }
    for r in RESINS {
        for spelt in [r.name.to_string(), r.name.to_lowercase().replace(' ', "_"), r.name.to_uppercase().replace(' ', "-")] {
            let m = Material::builtin(&spelt).unwrap_or_else(|| panic!("{spelt}"));
            assert!(m.is_resin() && m.problem().is_none() && m.name == r.name);
            assert_eq!((m.e_xy, m.e_z, m.s_xy, m.s_z, m.nu, m.density, m.max_temp_c), (r.e, r.e, r.s, r.s, RESIN_NU, r.density, r.hdt));
            assert!(m.source().unwrap().contains(r.url) && m.source().unwrap().contains(r.revision));
            assert!(m.notes().iter().any(|n| n.contains("not calibrated")) && m.notes().iter().any(|n| n.contains("assumption")));
        }
        assert!(r.elongation >= RESIN_BRITTLE, "{} would need the brittle note", r.name);
    }
    // The other materials are not resins and carry no source.
    for n in Material::names() {
        let m = Material::builtin(n).unwrap();
        assert!(!m.is_resin() && m.source().is_none() && m.notes().is_empty(), "{n}");
    }
    eprintln!("{}", Material::builtin("Alpha Grey").unwrap().source().unwrap());
    for n in Material::builtin("Alpha Grey").unwrap().notes() {
        eprintln!("  {n}");
    }

    // A cantilever against beam theory with the sheet's modulus; the same lying and standing.
    let (l, b, t, f) = (60.0f64, 10.0f64, 6.0f64, 10.0f64);
    let m = cuboid([0.0; 3], [l, b, t], 0);
    let i = b * t * t * t / 12.0;
    let problem = |mat: &Material| Problem::new(&m, mat.clone()).fix("wall", face([0.0; 3], [0.0, b, t])).force("tip", face([l, 0.0, 0.0], [l, b, t]), [0.0, 0.0, -f]);
    let mut first: Option<(f64, f64)> = None;
    for name in ["Alpha Grey", "Alpha Clear Max Cure"] {
        let mat = Material::builtin(name).unwrap();
        let g = mat.e_xy / (2.0 * (1.0 + RESIN_NU));
        let theory = f * l.powi(3) / (3.0 * mat.e_xy * i) + 1.2 * f * l / (g * b * t);
        let mut seen = Vec::new();
        for bz in [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0]] {
            let mut p = problem(&mat);
            p.build_z = bz;
            let s = solve_on(&p, 1.0).unwrap();
            near(&format!("{name} cantilever"), -s.displacement_at([l, b / 2.0, t / 2.0]).unwrap()[2], theory, 4.0);
            assert_eq!(s.mode, Mode::Yield);
            near("mass", s.mass, mat.density * 1e-3 * l * b * t, 0.01);
            seen.push((s.max_deflection, s.safety));
        }
        // No layers: the build direction changes nothing.
        assert!((seen[0].0 / seen[1].0 - 1.0).abs() < 1e-9 && (seen[0].1 / seen[1].1 - 1.0).abs() < 1e-9, "{seen:?}");
        if name == "Alpha Grey" {
            first = Some(seen[0]);
        }
    }
    // Print settings with a resin are refused, with the reason.
    let grey = Material::builtin("Alpha Grey").unwrap();
    let mut p = problem(&grey);
    p.print = Some(Print::new(3, 20.0));
    let e = solve_on(&p, 1.0).err().unwrap();
    eprintln!("{e}");
    assert!(matches!(&e, Unknown::BadInput(s) if s.contains("resin")));
    // Held for days: a fifth of the stiffness, 0.4 of the strength. Cyclic: a fifth of the strength.
    // (A tenth of the load: five times the movement of the full one is beyond what a linear solve may report.)
    let (short_move, short_safety) = first.unwrap();
    let (short_move, short_safety) = (0.1 * short_move, 10.0 * short_safety);
    let mut p = Problem::new(&m, grey.clone()).fix("wall", face([0.0; 3], [0.0, b, t])).force("tip", face([l, 0.0, 0.0], [l, b, t]), [0.0, 0.0, -0.1 * f]);
    p.duration = Duration::Sustained;
    let s = solve_on(&p, 1.0).unwrap();
    near("sustained movement", s.max_deflection, short_move / RESIN_SUSTAINED.1, 0.01);
    near("sustained safety", s.safety, short_safety * RESIN_SUSTAINED.0, 0.01);
    p.duration = Duration::Cyclic;
    let s = solve_on(&p, 1.0).unwrap();
    near("cyclic safety", s.safety, short_safety * RESIN_CYCLIC, 0.01);
}

/// The adjoint solve of the design loop against plain differences: how the
/// weighed sum of (stress / strength)^2 over the cells changes with one
/// cell's stiffness.
#[test]
fn adjoint_slope_of_the_stress_measure() {
    let m = cuboid([0.0; 3], [24.0, 8.0, 8.0], 0);
    let mat = Material::builtin("PLA").unwrap();
    for bz in [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]] {
        let mut p = Problem::new(&m, mat.clone()).fix("wall", face([0.0; 3], [0.0, 8.0, 8.0])).force("tip", face([24.0, 0.0, 0.0], [24.0, 8.0, 8.0]), [0.0, 3.0, -10.0]);
        p.build_z = bz;
        p.print = solid_pla();
        p.tolerance = 1e-11;
        let d = 1e-3f32;
        let picks = [7usize, 50, 101, 150];
        let mut weights: Vec<f64> = Vec::new();
        let mut base: Vec<f32> = Vec::new();
        let mut slope: Vec<f64> = Vec::new();
        let mut sums: Vec<f64> = Vec::new();
        let mut asked = false;
        let mut turn = 0usize;
        solve_design_with(&p, None, 2.0, &mut |st: &DesignStep| {
            let n = st.use2.len();
            if weights.is_empty() {
                assert!(n > 150, "{n} cells");
                // Uneven weights, and an uneven design to start from.
                weights = (0..n).map(|c| 0.5 + ((c * 7919) % 13) as f64 / 13.0).collect();
                base = (0..n).map(|c| 0.4 + 0.6 * ((c * 104729) % 17) as f32 / 17.0).collect();
                return DesignAnswer::Solve(base.clone());
            }
            if !asked {
                asked = true;
                return DesignAnswer::Adjoint(weights.clone());
            }
            if let Some(mu) = st.mutual {
                slope = mu.to_vec();
            } else {
                sums.push((0..n).map(|c| weights[c] * st.use2[c]).sum());
            }
            if turn == 2 * picks.len() {
                return DesignAnswer::End;
            }
            let mut next = base.clone();
            next[picks[turn / 2]] += if turn % 2 == 0 { d } else { -d };
            turn += 1;
            DesignAnswer::Solve(next)
        })
        .unwrap();
        assert_eq!(sums.len(), 2 * picks.len());
        for (k, c) in picks.iter().enumerate() {
            let plain = (sums[2 * k] - sums[2 * k + 1]) / (2.0 * d as f64);
            near("adjoint slope", slope[*c], plain, 2.0);
        }
    }
}
