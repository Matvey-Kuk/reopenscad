//! Tests written against the findings of an independent review. Numbers in comments are what
//! the code did before the fix.
use reopenscad_airflow::cases;
use reopenscad_airflow::par::Par;

/// Finding 3: the air must not create heat. Before: carried / released
/// 1.066 (1.097 by the reviewer's complete budget).
#[test]
fn f03_air_conserves_heat() {
    let par = Par::new(4);
    let r = cases::heated_block_run(1, 0.2, 50, &par);
    println!("F03 {r:?}");
    assert!((r.carried + r.stored - r.surface).abs() < 1e-6, "{r:?}");
    assert!((r.carried - 1.0).abs() < 0.01 && (r.surface - 1.0).abs() < 0.01, "{r:?}");
    // No heat source: every cell stays at ambient.
    let z = cases::heated_block_run(1, 0.0, 50, &par);
    assert!(z.air_max < 1e-9 && z.rise.abs() < 1e-9, "{z:?}");
}

use reopenscad_airflow::boundary::Builder;
use reopenscad_airflow::collide::Model;
use reopenscad_airflow::sim::Flow;
use reopenscad_airflow::voxel::{voxelise, Grid};
use reopenscad_geom::testkit;

/// Finding 8: a cell that touches two bodies must give each its own share
/// of the wall force. Before: the first body met got both (5.0e-5 and 0).
#[test]
fn f08_forces_go_to_the_body_each_link_hits() {
    let par = Par::new(2);
    // One layer of air (y = 2) between two plates, driven along x.
    let mut b = Builder::new([8, 5, 4], [true, false, true]);
    b.tag_where(|p| if p[1] < 2 { Some(2) } else if p[1] > 2 { Some(3) } else { None });
    let mut f = Flow::<f64>::new(b.build(), Model::Rr3b, 0.8, 0.0);
    f.lat.gforce = [1e-6, 0.0, 0.0];
    f.run(400, &par);
    let (lo, hi) = (f.lat.body_force(2), f.lat.body_force(3));
    let all = f.lat.body_force(0);
    println!("F08 {lo:?} {hi:?} {all:?}");
    let total = 1e-6 * 8.0 * 4.0;
    assert!((all[0] / total - 1.0).abs() < 1e-3, "{all:?}");
    assert!((lo[0] / hi[0] - 1.0).abs() < 1e-6 && (lo[0] / (0.5 * total) - 1.0).abs() < 1e-3, "{lo:?} {hi:?}");
    // Swapped tags give swapped forces.
    let mut b = Builder::new([8, 5, 4], [true, false, true]);
    b.tag_where(|p| if p[1] < 2 { Some(3) } else if p[1] > 2 { Some(2) } else { None });
    let mut g = Flow::<f64>::new(b.build(), Model::Rr3b, 0.8, 0.0);
    g.lat.gforce = [1e-6, 0.0, 0.0];
    g.run(400, &par);
    assert_eq!(g.lat.body_force(3), lo);
    assert_eq!(g.lat.body_force(2), hi);
}

/// Finding 16: an interpolated wall must not read a population from behind
/// a second wall. Before: the density behind the sheet changed the cell.
#[test]
fn f16_interpolation_does_not_reach_through_a_thin_wall() {
    let par = Par::new(1);
    let run = |behind: f64| {
        let grid = Grid::covering([0.0; 3], [12.0, 6.0, 6.0], 1.0);
        let mut b = Builder::new(grid.n, [false; 3]);
        b.bouzidi = true;
        // A sheet between cells 4 and 5, and a block whose face is 0.3
        // cells beyond the centre of cell 5.
        voxelise(&mut b, &grid, &testkit::cuboid([4.9, -2.0, -2.0], [5.1, 8.0, 8.0], Default::default()), 2);
        voxelise(&mut b, &grid, &testkit::cuboid([5.8, -2.0, -2.0], [9.0, 8.0, 8.0], Default::default()), 3);
        let mut f = Flow::<f64>::new(b.build(), Model::Rr3b, 0.8, 0.0);
        f.lat.init(|p| (if p[0] < 5 { behind } else { 0.0 }, [0.0; 3]));
        f.run(1, &par);
        f.lat.macro_at(f.lat.cell(5, 3, 3))
    };
    assert_eq!(run(0.0), run(0.05));
}

/// Finding 18: a caller that shortens a public buffer gets a panic, not a
/// write outside it.
#[test]
#[should_panic(expected = "buffer")]
fn f18_step_checks_its_buffers() {
    let b = Builder::new([6, 6, 6], [false; 3]);
    let mut f = Flow::<f32>::new(b.build(), Model::Rr3b, 0.8, 0.0);
    f.lat.store_u();
    f.lat.u.truncate(10);
    f.run(1, &Par::new(1));
}

use reopenscad_airflow::heat::Thermal;

/// Finding 2 (solver level): a powered solid with no way out for its heat
/// has no steady temperature. Before: 20 C, zero iterations, residual 1.
#[test]
fn f02_powered_solid_without_a_sink_is_reported() {
    let mut b = Builder::new([5, 5, 5], [false; 3]);
    // One heated cell (2) wrapped in cells that pass no heat (3).
    b.tag_where(|p| {
        let d = (0..3).map(|a| (p[a] as i64 - 2).abs()).sum::<i64>();
        if d == 0 { Some(2) } else if d == 1 { Some(3) } else { None }
    });
    let tags = b.tag.clone();
    let lat = b.build::<f32>();
    let mut th = Thermal::new(&tags, lat.s, [false; 3], 20.0, 1e-3, 1e-5, 0.026, 1200.0, 0.6);
    th.set_solid(2, 1.0);
    assert_eq!(th.set_power(2, 1.0), 1);
    let r = th.solve_solids(Some(&lat), 1e-8, 500, 1.0);
    println!("F02 {r:?}");
    assert_eq!(r.no_path, 1, "{r:?}");
    assert!(!r.ok());
    // With the wrap conducting, there is a path and an answer above ambient.
    th.set_solid(3, 1.0);
    let r = th.solve_solids(Some(&lat), 1e-10, 500, 1.0);
    assert!(r.ok() && r.no_path == 0 && th.max_of(2).unwrap().0 > 20.0, "{r:?}");
    // A solve that runs out of iterations says so.
    let r = th.solve_solids(Some(&lat), 1e-30, 1, 1.0);
    assert!(!r.ok(), "{r:?}");
}

/// Finding 12: the damping layer at open faces must not conduct heat.
/// (Found by reading; the test was written with the fix.)
#[test]
fn f12_sponge_is_not_heat_conduction() {
    let par = Par::new(2);
    let run = |sponge: f32| {
        let mut b = Builder::new([9, 9, 9], [false; 3]);
        if sponge > 0.0 {
            b.sponge = vec![sponge; b.tag.len()];
        }
        let tags = b.tag.clone();
        let mut f = Flow::<f32>::new(b.build(), Model::Rr3b, 0.51, 0.16);
        f.lat.store_u();
        f.lat.store_tau();
        let mut th = Thermal::new(&tags, f.lat.s, [false; 3], 20.0, 1e-3, 1e-5, 0.026, 1200.0, 0.51);
        let c = f.lat.cell(4, 4, 4);
        th.t[c] = 30.0;
        for _ in 0..50 {
            f.step(&par);
            th.step_air(&f.lat, &par);
        }
        th.t[c]
    };
    let (plain, damped) = (run(0.0), run(0.3));
    println!("F12 {plain} {damped}");
    assert!((plain - damped).abs() < 1e-9, "{plain} {damped}");
}

/// A0b: radiation against a closed form. A thin hot plate in still air
/// held at ambient: power = area x (conduction to the first air cell +
/// emissivity x sigma x (T^4 - Ta^4)).
#[test]
fn radiation_matches_closed_form() {
    let n = 9;
    let mut b = Builder::new([n, n, n], [false; 3]);
    b.tag_where(|p| (p[2] == 4 && (2..7).all(|v| v != 99) && p[0] >= 2 && p[0] < 7 && p[1] >= 2 && p[1] < 7).then_some(2));
    let tags = b.tag.clone();
    let lat = b.build::<f32>();
    let (dx, k_air, eps, watts) = (2e-3, 0.026, 0.9, 0.5);
    let mut th = Thermal::new(&tags, lat.s, [false; 3], 20.0, dx, 1e-5, k_air, 1200.0, 0.6);
    th.set_solid(2, 400.0);
    th.set_power(2, watts);
    th.set_emissivity(2, eps);
    let mut last = Default::default();
    for _ in 0..40 {
        last = th.solve_solids(Some(&lat), 1e-12, 2000, 1.0);
    }
    let t = th.max_of(2).unwrap().0;
    // Faces: 2 x 25 large and 20 on the rim, each to an air cell half a
    // cell away at ambient; all see the box.
    let area = 70.0 * dx * dx;
    let g = k_air / (0.5 * dx);
    let (ta, mut x) = (293.15f64, 320.0f64);
    for _ in 0..60 {
        let f = area * (g * (x - ta) + eps * 5.670374e-8 * (x.powi(4) - ta.powi(4))) - watts;
        x -= f / (area * (g + 4.0 * eps * 5.670374e-8 * x.powi(3)));
    }
    println!("RAD t {t} exact {} radiated {} of {watts}", x - 273.15, last.radiated);
    assert!((t - (x - 273.15)).abs() < 0.02 * (x - 273.15 - 20.0), "{t} {}", x - 273.15);
    let rad = area * eps * 5.670374e-8 * (x.powi(4) - ta.powi(4));
    assert!((last.radiated / rad - 1.0).abs() < 0.02, "{} {rad}", last.radiated);
    // Faces that look at another surface do not radiate to ambient: a
    // second plate two cells above hides the first plate's top face.
    let mut b = Builder::new([n, n, n], [false; 3]);
    b.tag_where(|p| ((p[2] == 4 || p[2] == 7) && p[0] >= 2 && p[0] < 7 && p[1] >= 2 && p[1] < 7).then_some(if p[2] == 4 { 2 } else { 3 }));
    let tags = b.tag.clone();
    let lat = b.build::<f32>();
    let mut th = Thermal::new(&tags, lat.s, [false; 3], 20.0, dx, 1e-5, k_air, 1200.0, 0.6);
    th.set_solid(2, 400.0);
    th.set_power(2, watts);
    th.set_emissivity(2, eps);
    for _ in 0..40 {
        last = th.solve_solids(Some(&lat), 1e-12, 2000, 1.0);
    }
    let t2 = th.max_of(2).unwrap().0;
    println!("RAD hidden top: t {t2} radiated {}", last.radiated);
    assert!(t2 > t + 0.5 && last.radiated < 0.75 * rad, "{t2} {}", last.radiated);
}

use reopenscad_airflow::api::*;
use reopenscad_airflow::cases::rect_tube;

fn quiet(_: &Progress) -> bool {
    true
}

fn part(name: &str, lo: [f64; 3], hi: [f64; 3]) -> Part {
    Part { name: name.into(), mesh: testkit::cuboid(lo, hi, 0), thermal: None, watts: 0.0 }
}

const Z: [f64; 3] = [0.0, 0.0, 1.0];
const X: [f64; 3] = [1.0, 0.0, 0.0];

fn rect(zc: f64, w: f64) -> Region {
    Region::Rect { centre: [0.0, 0.0, zc], axis: Z, across: X, size: [w, w], layers: 1.0 }
}

/// A 10 x 10 mm tube along z in a closed box, 1 mm cells.
/// As the front end does: one more try at the lattice speed the solver
/// names when the air was compressed.
fn run2(s: &Setup) -> Result<Solution, Unknown> {
    let mut s = s.clone();
    for _ in 0..3 {
        match run(&s, &mut quiet) {
            Err(Unknown::Compressed { try_lattice_speed, .. }) => s.options.lattice_speed = try_lattice_speed,
            r => return r,
        }
    }
    run(&s, &mut quiet)
}

fn tube(len: f64) -> Setup {
    let mut s = Setup::new([-7.0, -7.0, 0.0], [7.0, 7.0, len], 1.0);
    s.faces = Faces::Closed;
    s.options.threads = 2;
    s.parts.push(Part { name: "Tube".into(), mesh: rect_tube(10.0, 10.0, 1.5, -5.0, len + 5.0), thermal: None, watts: 0.0 });
    s
}

/// Finding 1 and 14: a fan on a face of the box must move air (or be
/// refused), and a fan gives the same flow wherever it sits on the grid.
/// Review: face fan settled at 30 Pa with 0 m3/h.
#[test]
fn f01_fan_on_a_face_and_fan_between_cells() {
    let curve = vec![[0.0, 30.0], [1.0, 0.0]];
    let mut s = Setup::new([0.0; 3], [10.0; 3], 1.0);
    s.options.threads = 2;
    s.openings.push(Opening { name: "fan".into(), region: Region::Disc { centre: [5.0, 5.0, 0.0], axis: Z, d: 8.0, hub: 0.0, layers: 1.0 }, axis: Z, kind: OpeningKind::Fan(curve.clone()) });
    match run(&s, &mut quiet) {
        Err(e) => println!("F01 refused: {e}"),
        Ok(sol) => {
            let (q, dp) = (sol.flow_rate("fan"), sol.fan_pressure("fan"));
            println!("F01 face fan: q {q:?} dp {dp:?} settled {}", sol.info.settled);
            if let (Ok(q), Ok(dp)) = (q, dp) {
                assert!(q.value > 0.05, "a fan with a number must move air: {q} {dp}");
                assert!((dp.value - 30.0 * (1.0 - q.value)).abs() < 3.0, "{q} {dp}");
            }
        }
    }
    // The same fan in a tube, on a cell centre and between two.
    let mut flows = Vec::new();
    for zc in [10.5, 10.0, 10.25] {
        let mut s = tube(30.0);
        s.faces = Faces::Open;
        s.openings.push(Opening { name: "fan".into(), region: Region::Disc { centre: [0.0, 0.0, zc], axis: Z, d: 9.0, hub: 0.0, layers: 1.0 }, axis: Z, kind: OpeningKind::Fan(curve.clone()) });
        let sol = run(&s, &mut quiet).unwrap();
        let (q, dp) = (sol.flow_rate("fan"), sol.fan_pressure("fan"));
        println!("F01 fan at z {zc}: q {q:?} dp {dp:?}");
        let (q, dp) = (q.unwrap(), dp.unwrap());
        assert!((dp.value - 30.0 * (1.0 - q.value)).abs() < 1.5, "{q} {dp}");
        flows.push(q.value);
    }
    assert!((flows[1] / flows[0] - 1.0).abs() < 0.03 && (flows[2] / flows[0] - 1.0).abs() < 0.03, "{flows:?}");
    // Fan curves that are not curves.
    for bad in [vec![], vec![[0.0, 30.0], [0.0, 10.0]], vec![[0.0, f64::NAN], [1.0, 0.0]]] {
        let mut s = tube(30.0);
        s.openings.push(Opening { name: "fan".into(), region: Region::Disc { centre: [0.0, 0.0, 10.5], axis: Z, d: 9.0, hub: 0.0, layers: 1.0 }, axis: Z, kind: OpeningKind::Fan(bad) });
        let r = std::panic::catch_unwind(|| run(&s, &mut |_| true).err().map(|e| e.to_string()));
        assert!(matches!(r, Ok(Some(_))), "{r:?}");
    }
}

/// Finding 2 (through the interface): heat that cannot be solved for is an
/// Unknown. Review: watts on a part without thermal data vanish.
#[test]
fn f02_heat_without_an_answer_is_unknown() {
    let mut s = tube(30.0);
    s.openings.push(Opening { name: "in".into(), region: rect(0.0, 10.0), axis: Z, kind: OpeningKind::InletSpeed(1.0) });
    s.openings.push(Opening { name: "out".into(), region: rect(30.0, 10.0), axis: Z, kind: OpeningKind::Outlet });
    let mut a = s.clone();
    a.parts.push(Part { watts: 1.0, ..part("Heater", [-2.0, -5.5, 10.0], [2.0, -2.0, 14.0]) });
    let e = run(&a, &mut quiet).err().expect("watts without thermal data");
    println!("F02 {e}");
    assert!(matches!(e, Unknown::BadSetup { .. }));
    // A heater in a closed box with no opening: nothing takes the heat away.
    let mut c = Setup::new([0.0; 3], [12.0; 3], 1.0);
    c.faces = Faces::Closed;
    c.options.threads = 2;
    c.options.max_steps = 3000;
    c.parts.push(Part { thermal: Some(Solid { k: 5.0, emissivity: 0.0 }), watts: 0.5, ..part("Heater", [4.0, 4.0, 4.0], [8.0, 8.0, 8.0]) });
    match run(&c, &mut quiet) {
        Err(e) => println!("F02 closed box: {e}"),
        Ok(sol) => {
            let t = sol.temperature_of("Heater");
            println!("F02 closed box: {t:?}");
            assert!(t.is_err(), "{t:?}");
        }
    }
}

/// An orifice plate with a square hole of side `hole` at z in the tube.
fn orifice(s: &mut Setup, z: f64, hole: f64) {
    let h = 0.5 * hole;
    s.parts.push(part("Plate-a", [-5.5, h, z], [5.5, 5.5, z + 2.0]));
    s.parts.push(part("Plate-b", [-5.5, -5.5, z], [5.5, -h, z + 2.0]));
    s.parts.push(part("Plate-c", [h, -5.5, z], [5.5, 5.5, z + 2.0]));
    s.parts.push(part("Plate-d", [-5.5, -5.5, z], [-h, 5.5, z + 2.0]));
}

/// Finding 4: a throat inside the duct sets the resolution, not the ports.
/// Review: two wide ports give the smooth class through a 2-cell throat.
#[test]
fn f04_internal_throat_sets_the_class() {
    let mut s = tube(40.0);
    orifice(&mut s, 20.0, 2.0);
    s.openings.push(Opening { name: "in".into(), region: rect(0.0, 10.0), axis: Z, kind: OpeningKind::InletSpeed(0.02) });
    s.openings.push(Opening { name: "out".into(), region: rect(40.0, 10.0), axis: Z, kind: OpeningKind::Outlet });
    s.openings.push(Opening { name: "a".into(), region: rect(10.5, 10.0), axis: Z, kind: OpeningKind::Gate });
    match run(&s, &mut quiet) {
        Err(e) => {
            println!("F04 {e}");
            assert!(matches!(e, Unknown::TooCoarse { .. }), "{e}");
        }
        Ok(sol) => {
            let p = sol.pressure("a");
            println!("F04 across {} pressure {p:?}", sol.info.cells_across);
            assert!(sol.info.cells_across <= 3.0);
            assert!(!matches!(p, Ok(v) if v.class == Class::Smooth), "{p:?}");
        }
    }
    // A 8-cell hole is seen as 8 cells, not as the 10 of the ports.
    let mut s = tube(40.0);
    orifice(&mut s, 20.0, 8.0);
    s.openings.push(Opening { name: "in".into(), region: rect(0.0, 10.0), axis: Z, kind: OpeningKind::InletSpeed(0.02) });
    s.openings.push(Opening { name: "out".into(), region: rect(40.0, 10.0), axis: Z, kind: OpeningKind::Outlet });
    let sol = run(&s, &mut quiet).unwrap();
    println!("F04 wide hole: across {}", sol.info.cells_across);
    assert!(sol.info.cells_across >= 7.0 && sol.info.cells_across <= 8.0, "{}", sol.info.cells_across);
}

/// Findings 5 and 10: every opening counts the same thing (mass that
/// crosses it), a gate narrower than its passage still meters the whole
/// passage, and an inlet's speed is not scaled up when part of it is
/// covered.
#[test]
fn f05_f10_one_flow_definition() {
    let mut s = tube(40.0);
    // The inlet region is larger than the bore: its rim is covered.
    s.openings.push(Opening { name: "in".into(), region: rect(0.0, 12.0), axis: Z, kind: OpeningKind::InletSpeed(0.05) });
    s.openings.push(Opening { name: "small".into(), region: rect(20.5, 6.0), axis: Z, kind: OpeningKind::Gate });
    s.openings.push(Opening { name: "full".into(), region: rect(30.5, 10.0), axis: Z, kind: OpeningKind::Gate });
    s.openings.push(Opening { name: "out".into(), region: rect(40.0, 10.0), axis: Z, kind: OpeningKind::Outlet });
    let sol = run(&s, &mut quiet).unwrap();
    let q = |n: &str| sol.flow_rate(n).unwrap().value;
    let exact = 0.05 * 100e-6 * 3600.0;
    println!("F05 in {} small {} full {} out {} exact {exact}", q("in"), q("small"), q("full"), q("out"));
    // The first air layer at the walls takes no inflow: 0.0168 at this grid.
    assert!(q("in") <= exact * 1.001 && q("in") > 0.9 * exact, "speed inlet through the open part: {}", q("in"));
    for n in ["small", "full", "out"] {
        assert!((q(n) / q("in") - 1.0).abs() < 0.005, "{n} {}", q(n));
    }
}

/// Front-end bug 1: an inlet with air on both sides is a fan with a fixed
/// delivery. Before: always `Blocked` (the two sides cancelled).
#[test]
fn fixed_rate_fan_inside_the_box() {
    for kind in [OpeningKind::InletRate(0.02), OpeningKind::InletSpeed(0.02 / 3600.0 / 100e-6)] {
        let mut s = tube(40.0);
        s.faces = Faces::Open;
        s.openings.push(Opening { name: "fan".into(), region: rect(15.5, 10.0), axis: Z, kind });
        s.openings.push(Opening { name: "gate".into(), region: rect(30.5, 10.0), axis: Z, kind: OpeningKind::Gate });
        let sol = run2(&s).unwrap();
        let (f, g) = (sol.flow_rate("fan").unwrap(), sol.flow_rate("gate").unwrap());
        println!("RATE fan {f} gate {g}");
        // A rate is delivered exactly; a speed is kept, and the air layer
        // at the walls takes none (0.0187 at this grid).
        let tol = if matches!(s.openings[0].kind, OpeningKind::InletRate(_)) { 0.01 } else { 0.08 };
        assert!((f.value / 0.02 - 1.0).abs() < tol && (g.value / f.value - 1.0).abs() < 0.02, "{f} {g}");
    }
}

/// Front-end bug 2: a run that ends settled answers the force. Before:
/// settled at step 4550, then force drift 2.9 % > 2 %.
#[test]
fn settled_run_answers_the_force() {
    let mut s = Setup::new([-100.0, -100.0, -100.0], [100.0, 100.0, 200.0], 5.0);
    s.faces = Faces::Wind([0.0, 0.0, 15.0]);
    s.options.threads = 4;
    s.parts.push(part("Box", [-20.0, -25.0, -20.0], [20.0, 25.0, 20.0]));
    let sol = run(&s, &mut quiet).unwrap();
    let f = sol.force("Box");
    println!("FORCE settled {} steps {} {:?}", sol.info.settled, sol.info.steps, f.as_ref().map(|v| v[2]));
    assert_eq!(sol.info.settled, f.is_ok(), "{f:?}");
    if sol.info.settled {
        assert!(sol.drag("Box").is_ok());
    }
}

/// Finding 6: a run must not settle before the solids have answered the
/// air.
#[test]
fn f06_no_settling_before_the_heat_is_coupled() {
    let mut s = tube(40.0);
    s.ambient = 25.0;
    s.parts.push(Part { thermal: Some(Solid { k: 5.0, emissivity: 0.0 }), watts: 0.2, ..part("Chip", [-3.0, -5.5, 12.0], [3.0, -1.0, 18.0]) });
    s.openings.push(Opening { name: "in".into(), region: rect(0.0, 10.0), axis: Z, kind: OpeningKind::InletSpeed(1.0) });
    s.openings.push(Opening { name: "out".into(), region: rect(40.0, 10.0), axis: Z, kind: OpeningKind::Outlet });
    s.options.solid_every = 1_000_000;
    s.options.min_cells_across = 4.0;
    let sol = run(&s, &mut quiet).unwrap();
    let t = sol.temperature_of("Chip");
    println!("F06 {t:?} steps {} settled {}", sol.info.steps, sol.info.settled);
    assert!(!matches!(&t, Ok(v) if (v.value - 25.0).abs() < 1.0), "{t:?}");
}

/// Finding 7: air squeezed beyond what the solver's air allows is an
/// Unknown.
#[test]
fn f07_compressed_air_is_unknown() {
    let mut s = tube(30.0);
    s.parts.push(part("Cap", [-5.5, -5.5, 24.0], [5.5, 5.5, 27.0]));
    s.openings.push(Opening { name: "fan".into(), region: Region::Disc { centre: [0.0, 0.0, 10.5], axis: Z, d: 9.0, hub: 0.0, layers: 1.0 }, axis: Z, kind: OpeningKind::Fan(vec![[0.0, 80.0], [0.5, 0.0]]) });
    match run(&s, &mut quiet) {
        Err(e) => println!("F07 {e}"),
        Ok(sol) => {
            println!("F07 density swing {} dp {:?}", sol.info.density_swing, sol.fan_pressure("fan"));
            assert!(sol.info.density_swing < 0.03, "{}", sol.info.density_swing);
        }
    }
}

fn wind_box(body: Part) -> Setup {
    let mut s = Setup::new([-40.0, -40.0, -30.0], [40.0, 40.0, 64.0], 2.0);
    s.faces = Faces::Wind([0.0, 0.0, 5.0]);
    s.options.threads = 4;
    s.options.max_passes = 5.0;
    s.parts.push(body);
    s
}

/// Finding 9: drag of a rounded body in fast air, of a body that is not
/// there, of a body that fills the tunnel, and lift along the wind are
/// Unknown.
#[test]
fn f09_drag_only_where_it_is_validated() {
    let ball = Part { name: "Ball".into(), mesh: testkit::sphere(8.0, 24, 12, 0), thermal: None, watts: 0.0 };
    let sol = run(&wind_box(ball), &mut quiet).unwrap();
    let d = sol.drag("Ball");
    println!("F09 ball {d:?}");
    assert!(matches!(d, Err(ref e) if !matches!(e, Unknown::NotSettled { .. })), "{d:?}");
    let sol = run2(&wind_box(part("Cube", [-7.0, -7.0, -7.0], [7.0, 7.0, 7.0]))).unwrap();
    let d = sol.drag("Cube");
    println!("F09 cube {d:?}");
    match d {
        Ok(v) => assert_eq!(v.class, Class::Rough),
        Err(e) => assert!(matches!(e, Unknown::NotSettled { .. }), "{e}"),
    }
    assert!(matches!(sol.lift("Cube", [0.0, 0.0, 1.0]), Err(Unknown::BadSetup { .. })));
    // A body outside the box.
    match run(&wind_box(part("Far", [100.0, 100.0, 100.0], [110.0, 110.0, 110.0])), &mut quiet) {
        Err(e) => println!("F09 far: {e}"),
        Ok(sol) => assert!(sol.drag("Far").is_err()),
    }
    // A body that fills a fifth of the tunnel.
    let sol = run(&wind_box(part("Big", [-18.0, -18.0, -6.0], [18.0, 18.0, 6.0])), &mut quiet).unwrap();
    let d = sol.drag("Big");
    println!("F09 big {d:?}");
    assert!(matches!(d, Err(ref e) if !matches!(e, Unknown::NotSettled { .. })), "{d:?}");
}

/// Finding 17: a pressure drop keeps the error of the two readings.
/// Finding 19: malformed setups are refused, not run or crashed on.
#[test]
fn f17_f19_bands_of_differences_and_malformed_setups() {
    let mut s = tube(40.0);
    s.openings.push(Opening { name: "in".into(), region: rect(0.0, 10.0), axis: Z, kind: OpeningKind::InletSpeed(0.05) });
    s.openings.push(Opening { name: "a".into(), region: rect(25.5, 10.0), axis: Z, kind: OpeningKind::Gate });
    s.openings.push(Opening { name: "b".into(), region: rect(35.5, 10.0), axis: Z, kind: OpeningKind::Gate });
    s.openings.push(Opening { name: "out".into(), region: rect(40.0, 10.0), axis: Z, kind: OpeningKind::Outlet });
    let sol = run(&s, &mut quiet).unwrap();
    let (a, b, d) = (sol.pressure("a").unwrap(), sol.pressure("b").unwrap(), sol.pressure_drop("a", "b").unwrap());
    println!("F17 a {a} b {b} drop {d}");
    assert!(d.band >= 0.999 * a.band.max(b.band), "{d} {a} {b}");
    let cases: Vec<(&str, Box<dyn Fn(&mut Setup)>)> = vec![
        ("solid_every 0", Box::new(|s: &mut Setup| s.options.solid_every = 0)),
        ("duplicate names", Box::new(|s: &mut Setup| s.openings[2].name = "a".into())),
        ("grid nan", Box::new(|s: &mut Setup| s.grid = f64::NAN)),
        ("grid 0", Box::new(|s: &mut Setup| s.grid = 0.0)),
        ("box inside out", Box::new(|s: &mut Setup| s.hi[2] = -1.0)),
        ("probe nan", Box::new(|s: &mut Setup| s.probes.push(Probe { name: "p".into(), at: [f64::NAN, 0.0, 1.0] }))),
        ("zero axis", Box::new(|s: &mut Setup| s.openings[1].axis = [0.0; 3])),
        ("huge box", Box::new(|s: &mut Setup| s.hi = [1e300; 3])),
        ("ambient", Box::new(|s: &mut Setup| s.ambient = 400.0)),
    ];
    for (what, change) in cases {
        let mut bad = s.clone();
        change(&mut bad);
        let r = std::panic::catch_unwind(|| run(&bad, &mut |_| true).err().map(|e| e.to_string()));
        println!("F19 {what}: {r:?}");
        assert!(matches!(r, Ok(Some(_))), "{what}: {r:?}");
    }
    // A box whose height is not a whole number of cells: the outlet on its
    // top face is still an outlet.
    let mut t = tube(20.2);
    t.openings.push(Opening { name: "in".into(), region: rect(0.0, 10.0), axis: Z, kind: OpeningKind::InletSpeed(0.05) });
    t.openings.push(Opening { name: "out".into(), region: rect(20.2, 10.0), axis: Z, kind: OpeningKind::Outlet });
    let sol = run(&t, &mut quiet).unwrap();
    let (i, o) = (sol.flow_rate("in").unwrap().value, sol.flow_rate("out").unwrap().value);
    println!("F19 odd box: in {i} out {o}");
    assert!((o / i - 1.0).abs() < 0.005);
}

/// Finding 23 and missing test 10: the same bits for any thread count,
/// heat included.
#[test]
fn f23_heat_does_not_depend_on_threads() {
    let mut out = Vec::new();
    for threads in [1, 2, 3, 8] {
        let mut s = tube(30.0);
        s.options.threads = threads;
        s.options.max_steps = 600;
        s.options.min_cells_across = 4.0;
        s.gravity = Some([0.0, -9.81, 0.0]);
        s.parts.push(Part { thermal: Some(Solid { k: 5.0, emissivity: 0.5 }), watts: 0.2, ..part("Chip", [-3.0, -5.5, 12.0], [3.0, -1.0, 18.0]) });
        s.openings.push(Opening { name: "in".into(), region: rect(0.0, 10.0), axis: Z, kind: OpeningKind::InletSpeed(1.0) });
        s.openings.push(Opening { name: "out".into(), region: rect(30.0, 10.0), axis: Z, kind: OpeningKind::Outlet });
        let sol = run(&s, &mut quiet).unwrap();
        let bits: Vec<u32> = sol.field.temperature.iter().chain(&sol.field.speed).chain(&sol.field.pressure).map(|v| v.to_bits()).collect();
        out.push((sol.info.steps, bits));
    }
    assert!(out.iter().all(|o| *o == out[0]));
}

/// Front end, 18:37: a straight duct at Reynolds 7 400 on 12 cells lost
/// 23 Pa where 2 to 3 are expected (the eddy viscosity took the wall
/// shear for turbulence). With the wall law the friction factor is within
/// the turbulent band of Blasius. Before: see the table in the report.
#[test]
#[ignore = "four minutes; the wall law is experimental and off by default"]
fn turbulent_duct_friction_against_blasius() {
    let par = Par::new(4);
    let (f0, u0, _) = cases::turbulent_duct(12, 7400.0, 0.16, false, &par);
    println!("TURB n 12 Re 7400 without the wall law: f/Blasius {f0:.3} U/U0 {u0:.3}");
    let (f, u, steps) = cases::turbulent_duct(12, 7400.0, 0.16, true, &par);
    println!("TURB n 12 Re 7400: f/Blasius {f:.3} U/U0 {u:.3} steps {steps}");
    // Known limit: 25 to 35 % low on 8 to 12 cells (was 3.5 times high).
    assert!(f > 0.5 && f < 1.3 && f0 > 2.0, "{f} {f0}");
}

/// Finding 15: an open sheet is not a part, even where it cuts an even
/// number of links.
#[test]
fn f15_open_sheet_is_refused() {
    let mut s = tube(30.0);
    let mut sheet = testkit::cuboid([-20.0, -20.0, 10.2], [20.0, 20.0, 10.4], 0);
    // Keep the two triangles of one large face only.
    let keep: Vec<usize> = (0..sheet.tris.len()).filter(|t| (0..3).all(|k| sheet.verts[sheet.tris[*t][k] as usize][2] == 10.2)).collect();
    sheet.tris = keep.iter().map(|t| sheet.tris[*t]).collect();
    sheet.src = keep.iter().map(|t| sheet.src[*t]).collect();
    assert_eq!(sheet.tris.len(), 2);
    s.parts.push(Part { name: "Sheet".into(), mesh: sheet, thermal: None, watts: 0.0 });
    let e = run(&s, &mut quiet).err().unwrap();
    // the four sides of the sheet are open edges; its diagonal is not
    assert!(matches!(&e, Unknown::OpenMesh { edges, .. } if edges.open == 4 && edges.shared == 0 && edges.lo == [-20.0, -20.0, 10.2] && edges.hi == [20.0, 20.0, 10.2]), "{e}");
}

/// A0b: progress carries stage, steps, time, measures and previews, and
/// previews do not change the result. `estimate` brackets the run.
#[test]
fn progress_previews_and_estimate() {
    let mut s = tube(60.0);
    s.faces = Faces::Open;
    s.openings.push(Opening { name: "fan".into(), region: Region::Disc { centre: [0.0, 0.0, 10.5], axis: Z, d: 9.0, hub: 0.0, layers: 1.0 }, axis: Z, kind: OpeningKind::Fan(vec![[0.0, 30.0], [1.0, 0.0]]) });
    s.probes.push(Probe { name: "p".into(), at: [0.5, 0.5, 40.5] });
    let est = estimate(&s, 20e6);
    let plain = run(&s, &mut quiet).unwrap();
    let mut p = s.clone();
    p.options.preview_seconds = Some(0.0);
    let (mut stages, mut previews, mut bytes, mut last) = (Vec::new(), 0usize, 0usize, None);
    let with = run(&p, &mut |pr: &Progress| {
        if stages.last() != Some(&pr.stage) {
            stages.push(pr.stage);
        }
        assert!(pr.step <= pr.max_steps && pr.cells > 0 && pr.sim_time > 0.0 && pr.cells_per_second > 0.0);
        if let Some(v) = &pr.preview {
            previews += 1;
            assert!(v.slice.n[0] <= 64 && v.slice.n[1] <= 64 && v.lines.len() <= 24);
            bytes = bytes.max(reopenscad_airflow::viz::slice_to_bytes(&v.slice).len() + reopenscad_airflow::viz::streamlines_to_bytes(&v.lines).len());
        }
        last = Some(pr.clone());
        true
    })
    .unwrap();
    let last = last.unwrap();
    println!("PROGRESS stages {stages:?} previews {previews} largest preview {bytes} B; last: step {} of {}..{} drift {:.4} measures {:?}", last.step, last.min_steps, last.max_steps, last.drift, last.measures);
    assert!(previews > 3 && bytes < 200_000);
    assert!(last.measures.iter().any(|m| m.name == "flow fan") && last.measures.iter().any(|m| m.name == "speed p"));
    assert_eq!(plain.info.steps, with.info.steps);
    assert_eq!(plain.flow_rate("fan").unwrap().value.to_bits(), with.flow_rate("fan").unwrap().value.to_bits());
    assert!(plain.info.steps >= est.steps_range[0] && plain.info.steps <= est.steps_range[1], "{} {:?}", plain.info.steps, est.steps_range);
    let lines = plain.flow_lines(40);
    let size = reopenscad_airflow::viz::streamlines_to_bytes(&lines).len();
    println!("LINES {} lines, {} vertices, {size} B", lines.len(), lines.iter().map(|l| l.points.len()).sum::<usize>());
    assert!(lines.len() >= 10 && size < 1_300_000);
    let cps = benchmark(2, 0.2);
    println!("BENCH {:.1} M cell updates/s on 2 threads", cps / 1e6);
    assert!(cps > 1e5);
}
