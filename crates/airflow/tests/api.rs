use reopenscad_airflow::api::*;
use reopenscad_airflow::cases::{rect_tube, square_duct_k};
use reopenscad_geom::testkit;

fn quiet(_: &Progress) -> bool {
    true
}

/// A 10 x 10 mm tube, 60 mm long, fed at a fixed rate: flow at a gate equals
/// the inlet, and the pressure drop between two gates matches laminar theory.
#[test]
fn tube_with_inlet_gates_and_outlet() {
    let mut s = Setup::new([-7.0, -7.0, 0.0], [7.0, 7.0, 60.0], 1.0);
    s.faces = Faces::Closed;
    s.parts.push(Part { name: "Tube".into(), mesh: rect_tube(10.0, 10.0, 1.5, -5.0, 65.0), thermal: None, watts: 0.0 });
    let z = [0.0, 0.0, 1.0];
    let x = [1.0, 0.0, 0.0];
    let rect = |zc: f64| Region::Rect { centre: [0.0, 0.0, zc], axis: z, across: x, size: [10.0, 10.0], layers: 1.0 };
    // 0.05 m/s mean: Re = 33, developed after about 25 mm.
    let rate = 0.05 * 100e-6 * 3600.0;
    s.openings.push(Opening { name: "in".into(), region: rect(0.0), axis: z, kind: OpeningKind::InletRate(rate) });
    s.openings.push(Opening { name: "a".into(), region: rect(40.5), axis: z, kind: OpeningKind::Gate });
    s.openings.push(Opening { name: "b".into(), region: rect(55.5), axis: z, kind: OpeningKind::Gate });
    s.openings.push(Opening { name: "out".into(), region: rect(60.0), axis: z, kind: OpeningKind::Outlet });
    s.probes.push(Probe { name: "mid".into(), at: [0.5, 0.5, 50.5] });
    s.options.threads = 4;
    let est = estimate(&s, 20e6);
    assert_eq!(est.cells, 14 * 14 * 60);
    let sol = run(&s, &mut quiet).unwrap();
    assert!(sol.info.settled, "{:?}", sol.info);
    let qa = sol.flow_rate("a").unwrap();
    let qb = sol.flow_rate("b").unwrap();
    println!("rate {rate} a {qa} b {qb} steps {} {:.1}s", sol.info.steps, sol.info.seconds);
    assert!((qa.value / rate - 1.0).abs() < 0.01, "{}", qa.value);
    assert!((qb.value / qa.value - 1.0).abs() < 0.005);
    assert_eq!(qa.class, Class::Smooth);
    // Developed laminar loss over 15 mm: dp = q mu L / (K a^4).
    let dp = sol.pressure_drop("a", "b").unwrap();
    let mu = sol.units.nu * sol.units.rho;
    let exact = rate / 3600.0 * mu * 0.015 / (square_duct_k() * 1e-8);
    println!("dp {dp} exact {exact}");
    assert!((dp.value / exact - 1.0).abs() < 0.15, "{} {}", dp.value, exact);
    let d = sol.direction("mid").unwrap();
    assert!(d[2] > 0.999);
    let v = sol.speed("mid").unwrap();
    assert!(v.value > 0.09 && v.value < 0.11, "{}", v.value);
    assert!(matches!(sol.flow_rate("nope"), Err(Unknown::NoSuch { .. })));
    assert!(matches!(sol.temperature_at("mid"), Err(Unknown::NoThermal { .. })));
    assert!(matches!(sol.drag("Tube"), Err(Unknown::BadSetup { .. })));
}

#[test]
fn typed_unknowns() {
    let z = [0.0, 0.0, 1.0];
    let mut s = Setup::new([-7.0, -7.0, 0.0], [7.0, 7.0, 20.0], 1.0);
    s.options.threads = 2;
    s.parts.push(Part { name: "Tube".into(), mesh: rect_tube(10.0, 10.0, 1.5, -5.0, 25.0), thermal: None, watts: 0.0 });
    let rect = |zc: f64, w: f64| Region::Rect { centre: [0.0, 0.0, zc], axis: z, across: [1.0, 0.0, 0.0], size: [w, w], layers: 1.0 };
    // Too coarse: a 3 mm opening on a 1 mm grid.
    let mut a = s.clone();
    a.openings.push(Opening { name: "slot".into(), region: rect(10.5, 3.0), axis: z, kind: OpeningKind::Gate });
    let e = run(&a, &mut quiet).err().unwrap();
    assert!(matches!(e, Unknown::TooCoarse { .. }), "{e}");
    assert!(e.to_string().contains("try grid 0.50"), "{e}");
    // Blocked: an opening inside the wall.
    let mut a = s.clone();
    a.openings.push(Opening { name: "in".into(), region: Region::Box { lo: [5.05, -3.2, 4.0], hi: [6.45, 3.2, 12.0] }, axis: [1.0, 0.0, 0.0], kind: OpeningKind::Gate });
    let r = run(&a, &mut quiet);
    assert!(matches!(r, Err(Unknown::Blocked { .. })), "{:?} {:?}", r.as_ref().err(), r.as_ref().ok().map(|s| s.info.clone()));
    // Thin wall refused when the rule is on: a 0.4 mm plate.
    let mut a = s.clone();
    a.parts.push(Part { name: "Fin".into(), mesh: testkit::cuboid([-4.0, -4.0, 10.6], [4.0, 4.0, 10.9], 0), thermal: None, watts: 0.0 });
    a.options.thin_wall_cells = 0.5;
    let e = run(&a, &mut quiet).err().unwrap();
    assert!(matches!(e, Unknown::ThinWall { .. }), "{e}");
    // Open surface: a box with one triangle missing.
    let mut a = s.clone();
    let mut m = testkit::cuboid([-3.0, -3.0, 8.0], [3.0, 3.0, 14.0], 0);
    m.tris.pop();
    m.src.pop();
    a.parts.push(Part { name: "Broken".into(), mesh: m, thermal: None, watts: 0.0 });
    // The cause is the mesh, not the grid: the three edges of the missing triangle are told,
    // with a place on the face it was taken from.
    let e = run(&a, &mut quiet).err().unwrap();
    let Unknown::OpenMesh { part, edges } = &e else { panic!("{e}") };
    assert_eq!((part.as_str(), edges.open, edges.shared), ("Broken", 3, 0), "{e}");
    assert!((0..3).all(|k| edges.at[k] >= [-3.0, -3.0, 8.0][k] && edges.at[k] <= [3.0, 3.0, 14.0][k]), "{e}");
    assert!((0..3).filter(|k| edges.lo[*k] == edges.hi[*k]).count() == 1, "the edges of one flat face: {e}");
    let text = e.to_string();
    assert!(text.contains("3 edge(s) belong to one triangle only") && text.contains("another grid does not help") && !text.contains("on this grid"), "{text}");
    // Two boxes that touch along one edge: that edge lies between four triangles.
    let mut a = s.clone();
    let mut m = testkit::cuboid([-3.0, -3.0, 8.0], [0.0, 0.0, 14.0], 0);
    let other = testkit::cuboid([0.0, 0.0, 8.0], [3.0, 3.0, 14.0], 0);
    let base = m.verts.len() as u32;
    m.verts.extend(other.verts.iter().copied());
    m.tris.extend(other.tris.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
    m.src.extend(other.src.iter().copied());
    a.parts.push(Part { name: "Pinched".into(), mesh: m, thermal: None, watts: 0.0 });
    let e = run(&a, &mut quiet).err().unwrap();
    let Unknown::OpenMesh { edges, .. } = &e else { panic!("{e}") };
    assert_eq!((edges.open, edges.shared, edges.at), (0, 1, [0.0, 0.0, 11.0]), "{e}");
    assert!(e.to_string().contains("1 edge(s) are shared by three or more triangles"), "{e}");
    // The same boxes as two parts are closed, each of them.
    assert!(loose_edges(&testkit::cuboid([0.0, 0.0, 8.0], [3.0, 3.0, 14.0], 0)).is_none());
    // The other cause keeps its own words: a closed mesh the grid could not sort.
    let text = Unknown::OpenSurface { part: "Duct".into(), links: 4, at: [1.0, 2.0, 3.0] }.to_string();
    assert!(text.contains("although its mesh is closed") && text.contains("[1.0, 2.0, 3.0]") && text.contains("slightly different grid"), "{text}");
    // Cancelled, and not settled within the cap.
    let mut a = s.clone();
    a.openings.push(Opening { name: "in".into(), region: rect(0.0, 10.0), axis: z, kind: OpeningKind::InletSpeed(1.0) });
    a.openings.push(Opening { name: "out".into(), region: rect(20.0, 10.0), axis: z, kind: OpeningKind::Outlet });
    assert!(matches!(run(&a, &mut |_| false).err().unwrap(), Unknown::Cancelled { .. }));
    a.options.max_steps = 150;
    let sol = run(&a, &mut quiet).unwrap();
    assert!(!sol.info.settled);
    let e = sol.flow_rate("out").err().unwrap();
    assert!(matches!(e, Unknown::NotSettled { .. }), "{e}");
    // Too large.
    let mut a = s.clone();
    a.options.max_cells = 1000;
    assert!(matches!(run(&a, &mut quiet).err().unwrap(), Unknown::TooLarge { .. }));
}

/// A chip that releases heat on the floor of a small channel.
#[test]
fn heated_part_in_a_channel() {
    let z = [0.0, 0.0, 1.0];
    let mut s = Setup::new([-12.0, -7.0, 0.0], [12.0, 7.0, 40.0], 1.0);
    s.faces = Faces::Closed;
    s.ambient = 25.0;
    s.options.threads = 4;
    s.parts.push(Part { name: "Tube".into(), mesh: rect_tube(20.0, 10.0, 1.5, -5.0, 45.0), thermal: None, watts: 0.0 });
    s.parts.push(Part { name: "Chip".into(), mesh: testkit::cuboid([-3.0, -5.5, 12.0], [3.0, -1.0, 18.0], 0), thermal: Some(Solid { k: 5.0, emissivity: 0.0 }), watts: 0.2 });
    let rect = |zc: f64| Region::Rect { centre: [0.0, 0.0, zc], axis: z, across: [1.0, 0.0, 0.0], size: [20.0, 10.0], layers: 1.0 };
    s.openings.push(Opening { name: "in".into(), region: rect(0.0), axis: z, kind: OpeningKind::InletSpeed(0.15) });
    s.openings.push(Opening { name: "out".into(), region: rect(40.0), axis: z, kind: OpeningKind::Outlet });
    s.probes.push(Probe { name: "wake".into(), at: [0.5, -3.5, 24.5] });
    s.probes.push(Probe { name: "above".into(), at: [0.5, 3.5, 8.5] });
    let sol = run(&s, &mut quiet).unwrap();
    let chip = sol.temperature_of("Chip").unwrap();
    let wake = sol.temperature_at("wake").unwrap();
    let above = sol.temperature_at("above").unwrap();
    println!("chip {chip} wake {wake} above {above} steps {} {:.1}s settled {}", sol.info.steps, sol.info.seconds, sol.info.settled);
    assert!(chip.value > 35.0 && chip.value < 200.0, "{chip}");
    assert!(wake.value > 25.5 && wake.value < chip.value);
    assert!((above.value - 25.0).abs() < 0.2, "{above}");
    // The band is a share of the rise, not of the reading.
    assert!(chip.band < 0.5 * (chip.value - 25.0) && chip.band >= 0.15 * (chip.value - 25.0) - 1e-9);
    println!("heat balance {} residual {:.1e}", sol.info.heat_balance, sol.info.heat_residual);
    assert!((sol.info.heat_balance - 1.0).abs() < 0.1);
    assert!(matches!(sol.temperature_of("Tube"), Err(Unknown::NoThermal { .. })));
    // Radiation can only cool the chip.
    let mut r = s.clone();
    r.parts[1].thermal = Some(Solid { k: 5.0, emissivity: 0.9 });
    let cooler = run(&r, &mut quiet).unwrap().temperature_of("Chip").unwrap();
    println!("with radiation {cooler}");
    assert!(cooler.value < chip.value - 0.1);
    // Faster air makes the warm layer on the chip thinner than a cell of
    // this grid: no number, and the text says which grid would do.
    let mut fast = s.clone();
    fast.openings[0].kind = OpeningKind::InletSpeed(1.0);
    let e = run(&fast, &mut quiet).unwrap().temperature_of("Chip").err().expect("warm layer thinner than a cell");
    println!("{e}");
    assert!(matches!(e, Unknown::TooCoarse { .. }), "{e}");
}

/// A 12 mm cube in a 5 m/s wind on a coarse grid: a usable drag.
#[test]
fn cube_in_wind() {
    let mut s = Setup::new([-30.0, -30.0, -36.0], [30.0, 30.0, 60.0], 2.0);
    s.faces = Faces::Wind([0.0, 0.0, 5.0]);
    s.options.threads = 4;
    s.parts.push(Part { name: "Cube".into(), mesh: testkit::cuboid([-6.0, -6.0, -6.0], [6.0, 6.0, 6.0], 0), thermal: None, watts: 0.0 });
    let sol = run(&s, &mut quiet).unwrap();
    let d = sol.drag("Cube").unwrap();
    let cd = d.value / (0.5 * sol.units.rho * 25.0 * 144e-6);
    println!("drag {d} N, Cd {cd:.3}, lift {:?}, steps {} {:.1}s Re {:.0}", sol.lift("Cube", [0.0, 1.0, 0.0]).map(|v| v.value), sol.info.steps, sol.info.seconds, sol.info.reynolds);
    assert!(cd > 0.8 && cd < 1.6, "{cd}");
    assert_eq!(d.class, Class::Rough);
    assert!(d.band >= 0.3 * d.value.abs() - 1e-12);
}

/// Free cooling: a warm block in still air, gravity on. Slow to settle, so
/// not part of the fast suite; run with `--ignored --nocapture`.
#[test]
#[ignore]
fn free_cooling() {
    let mut s = Setup::new([-15.0, -15.0, 0.0], [15.0, 15.0, 40.0], 1.0);
    s.ambient = 25.0;
    s.gravity = Some([0.0, 0.0, -9.81]);
    s.options.threads = 4;
    s.options.max_steps = 120_000;
    s.parts.push(Part { name: "Block".into(), mesh: testkit::cuboid([-5.0, -5.0, 8.0], [5.0, 5.0, 14.0], 0), thermal: Some(Solid { k: 5.0, emissivity: 0.0 }), watts: 0.3 });
    s.probes.push(Probe { name: "plume".into(), at: [0.5, 0.5, 24.5] });
    let sol = run(&s, &mut quiet).unwrap();
    println!("free cooling: block {:?}\n plume speed {:?}\n plume T {:?}\n steps {} {:.0}s settled {} peak {:.2} m/s", sol.temperature_of("Block"), sol.speed("plume"), sol.temperature_at("plume"), sol.info.steps, sol.info.seconds, sol.info.settled, sol.info.peak_speed);
    let d = sol.direction("plume");
    println!(" direction {d:?}");
}
