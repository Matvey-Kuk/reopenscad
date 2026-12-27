//! Measurements of the strength engine. `s1a <section>...`
use reopenscad_geom::testkit::cuboid;
use reopenscad_structure::*;
#[allow(unused_imports)]
use reopenscad_structure::testparts;

fn beam(sec: &[String]) {
    if !sec.is_empty() && !sec.iter().any(|s| s == "beam") {
        return;
    }
    println!("\n### Cantilever, aluminium, 60 x 10 x 6 mm, 100 N at the end\n");
    println!("| grid mm | cells through 6 mm | solid cells | deflection mm | theory | error % | iterations | safety (judged) | time s |");
    println!("|---|---|---|---|---|---|---|---|---|");
    let (l, b, t, f) = (60.0, 10.0, 6.0, 100.0);
    let m = cuboid([0.0, 0.0, 0.0], [l, b, t], 0);
    let mat = Material::builtin("AL6061-T6").unwrap();
    let i = b * t * t * t / 12.0;
    let g = mat.e_xy / (2.0 * (1.0 + mat.nu));
    let theory = f * l * l * l / (3.0 * mat.e_xy * i) + 1.2 * f * l / (g * b * t);
    for h in [3.0, 2.0, 1.5, 1.0, 0.75, 0.5] {
        let p = Problem::new(&m, mat.clone())
            .fix("wall", Region::Box { lo: [0.0, 0.0, 0.0], hi: [0.0, b, t] })
            .force("tip", Region::Box { lo: [l, 0.0, 0.0], hi: [l, b, t] }, [0.0, 0.0, -f]);
        let t0 = std::time::Instant::now();
        match solve_on(&p, h) {
            Ok(s) => {
                let d = s.displacement_at([l, b / 2.0, t / 2.0]).unwrap()[2].abs();
                println!(
                    "| {h} | {:.1} | {} | {:.5} | {:.5} | {:+.2} | {} | {:.2} | {:.2} |",
                    t / h,
                    s.solid_cells,
                    d,
                    theory,
                    100.0 * (d / theory - 1.0),
                    s.stats.iterations,
                    s.safety,
                    t0.elapsed().as_secs_f64()
                );
            }
            Err(e) => println!("| {h} | | | {e} |"),
        }
    }
}

fn bracket(sec: &[String]) {
    if !sec.is_empty() && !sec.iter().any(|s| s == "bracket") {
        return;
    }
    let (m, wall) = (testparts::bracket(4.0), testparts::wall());
    let mat = Material::builtin("PETG").unwrap();
    println!("\n### Bracket, PETG 40 % infill, 3 walls, printed on its side, sustained\n");
    println!("| mount | load N | grid mm | cells | rounds | iterations | sag mm | safety | mode | at | mount-zone safety | reactions | time s |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for h in [1.0, 0.63, 0.5] {
        for glued in [false, true] {
            for load in [19.6] {
                let mut p = Problem::new(&m, mat.clone()).force("shelf", Region::Box { lo: [56.0, -8.0, 10.0], hi: [66.0, 8.0, 10.0] }, [0.0, 0.0, -load]);
                p.build_z = [0.0, 1.0, 0.0];
                p.print = Some(Print::new(3, 40.0));
                p.duration = Duration::Sustained;
                p = if glued {
                    p.fix("glue", Region::Box { lo: [0.0, -8.0, -30.0], hi: [0.0, 8.0, 30.0] })
                } else {
                    p.screw("screws", vec![Seat { at: [6.0, 0.0, 22.0], out: [1.0, 0.0, 0.0] }, Seat { at: [6.0, 0.0, -22.0], out: [1.0, 0.0, 0.0] }], 8.0, 4.5, Some(wall.clone()))
                };
                let t0 = std::time::Instant::now();
                match solve_on(&p, h) {
                    Ok(s) => {
                        let r: Vec<String> = s
                            .reactions
                            .iter()
                            .map(|r| format!("{} [{:.1}, {:.1}, {:.1}] {}/{} pull {:?} seat {:?}", r.name, r.force[0], r.force[1], r.force[2], r.holding, r.nodes, r.screw_pull.iter().map(|x| (x * 10.0).round() / 10.0).collect::<Vec<_>>(), r.seat_pressure.iter().map(|x| (x * 100.0).round() / 100.0).collect::<Vec<_>>()))
                            .collect();
                        println!(
                            "| {} | {load} | {h} | {} | {} | {} | {:.3} | {:.2} | {} | [{:.1}, {:.1}, {:.1}] | {:.2} | {} | {:.1} |",
                            if glued { "glued" } else { "screws + rest" },
                            s.solid_cells,
                            s.stats.rounds,
                            s.stats.iterations,
                            s.max_deflection,
                            s.safety,
                            s.mode.name(),
                            s.safety_at[0],
                            s.safety_at[1],
                            s.safety_at[2],
                            s.mount_zone_safety,
                            r.join("; "),
                            t0.elapsed().as_secs_f64()
                        );
                        for w in &s.warnings {
                            println!("warning: {w}");
                        }
                    }
                    Err(e) => println!("| {} | {load} | {h} | {e} |", if glued { "glued" } else { "screws + rest" }),
                }
            }
        }
    }
}

fn on(sec: &[String], name: &str) -> bool {
    sec.is_empty() || sec.iter().any(|s| s == name)
}

fn bx(lo: [f64; 3], hi: [f64; 3]) -> Region {
    Region::Box { lo, hi }
}

/// (peak stress, a movement) with their hand values, per case.
struct Case {
    name: &'static str,
    run: Box<dyn Fn(f64) -> Result<(f64, f64, usize), Unknown>>,
    peak: f64,
    moved: f64,
    grids: Vec<f64>,
}

fn cases() -> Vec<Case> {
    let al = Material::builtin("AL6061-T6").unwrap();
    let mut out = Vec::new();
    for d in [5.0f64, 8.0] {
        let (l, w, t, f) = (60.0, 20.0, 2.0, 1000.0);
        let m = testparts::plate_with_hole(l, w, t, d, 64);
        let x = 1.0 - d / w;
        let ktn = 2.0 + 0.284 * x - 0.6 * x * x + 1.32 * x * x * x;
        let mat = al.clone();
        out.push(Case {
            name: if d == 5.0 { "plate, hole 5 mm" } else { "plate, hole 8 mm" },
            peak: ktn * f / ((w - d) * t),
            moved: f64::NAN,
            grids: vec![0.63, 0.5, 0.4, 0.32, 0.25],
            run: Box::new(move |h| {
                let p = Problem::new(&m, mat.clone()).fix("grip", bx([0.0; 3], [0.0, w, t])).force("pull", bx([l, 0.0, 0.0], [l, w, t]), [f, 0.0, 0.0]);
                let s = solve_on(&p, h)?;
                Ok((mat.s_xy / s.safety, f64::NAN, s.solid_cells))
            }),
        });
    }
    {
        let (ri, ro, l, pr) = (5.0f64, 10.0f64, 6.0, 10.0);
        let m = testparts::tube(ri, ro, l, 96);
        let mat = al.clone();
        let hoop = pr * (ro * ro + ri * ri) / (ro * ro - ri * ri);
        out.push(Case {
            name: "tube under pressure",
            peak: (hoop * hoop + pr * pr + hoop * pr).sqrt(),
            moved: 2.0 * pr * ri * ri * ro / (mat.e_xy * (ro * ro - ri * ri)),
            grids: vec![1.0, 0.8, 0.63, 0.5, 0.4, 0.32],
            run: Box::new(move |h| {
                let mut p = Problem::new(&m, mat.clone()).pressure("inside", bx([-ri - 0.01, -ri - 0.01, 0.01], [ri + 0.01, ri + 0.01, l - 0.01]), pr);
                let pin = |name: &str, at: [f64; 3], axes: [bool; 3]| Support { name: name.into(), kind: SupportKind::Fix { region: Region::Near { points: vec![at], d: 1.5 * h }, axes } };
                p.supports.push(Support { name: "floor".into(), kind: SupportKind::Fix { region: bx([-ro, -ro, 0.0], [ro, ro, 0.0]), axes: [false, false, true] } });
                p.supports.push(pin("x1", [0.0, ro, 0.0], [true, false, false]));
                p.supports.push(pin("x2", [0.0, -ro, 0.0], [true, false, false]));
                p.supports.push(pin("y", [ro, 0.0, 0.0], [false, true, false]));
                let s = solve_on(&p, h)?;
                Ok((mat.s_xy / s.safety, s.displacement_at([ro, 0.0, 3.0]).unwrap()[0], s.solid_cells))
            }),
        });
    }
    {
        let (b, t, f, span) = (10.0f64, 6.0f64, 20.0f64, 70.0f64);
        let m = cuboid([0.0; 3], [80.0, b, t], 0);
        let mat = Material::builtin("PLA").unwrap();
        let i = b * t * t * t / 12.0;
        out.push(Case {
            name: "three-point bending, PLA",
            peak: 1.5 * f * span / (b * t * t),
            moved: f * span.powi(3) / (48.0 * mat.e_xy * i) + 1.2 * f * span / (4.0 * mat.g_z * b * t),
            grids: vec![2.0, 1.6, 1.25, 1.0, 0.8, 0.63, 0.5],
            run: Box::new(move |h| {
                let left = bx([5.0 - 0.4 * h, 0.0, 0.0], [5.0 + 0.4 * h, b, 0.0]);
                let mut p = Problem::new(&m, mat.clone())
                    .rest("left", left.clone())
                    .rest("right", bx([75.0 - 0.4 * h, 0.0, 0.0], [75.0 + 0.4 * h, b, 0.0]))
                    .force("press", bx([40.0 - 0.5 * h, 0.0, t], [40.0 + 0.5 * h, b, t]), [0.0, 0.0, -f]);
                p.supports.push(Support { name: "no slide".into(), kind: SupportKind::Fix { region: left, axes: [true, true, false] } });
                p.print = Some(Print::new(2, 100.0));
                let s = solve_on(&p, h)?;
                Ok((mat.s_xy / s.safety, -s.displacement_at([40.0, 5.0, 0.0]).unwrap()[2], s.solid_cells))
            }),
        });
    }
    {
        let (r, l, tq) = (5.0f64, 30.0f64, 5000.0f64);
        let m = testparts::bar(r, l, 96);
        let mat = al.clone();
        let g = mat.e_xy / (2.0 * (1.0 + mat.nu));
        let j = std::f64::consts::PI * r.powi(4) / 2.0;
        out.push(Case {
            name: "round bar in torsion",
            peak: 3f64.sqrt() * tq * r / j,
            moved: (tq * l / (g * j)).to_degrees(),
            grids: vec![1.25, 1.0, 0.8, 0.63, 0.5, 0.4],
            run: Box::new(move |h| {
                let (bottom, top) = (bx([-r, -r, 0.0], [r, r, 0.0]), bx([-r, -r, l], [r, r, l]));
                let p = Problem::new(&m, mat.clone()).fix("grip", bottom.clone()).torque("twist", top.clone(), [0.0, 0.0, tq]);
                let s = solve_on(&p, h)?;
                Ok((mat.s_xy / s.safety, s.bend_angle(&top, &bottom).unwrap(), s.solid_cells))
            }),
        });
    }
    out
}

fn band(sec: &[String]) {
    if !on(sec, "band") {
        return;
    }
    println!("\n### Two-grid bands against hand values\n");
    println!("Fine grid h, coarse grid two series steps up. error = fine against the hand value; step = |fine - coarse| / fine.\n");
    println!("| case | quantity | grid mm | coarse mm | cells | fine | coarse | hand value | error % | step % | error / step |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
    let mut rows: Vec<(bool, f64, f64, f64)> = Vec::new();
    for c in cases() {
        let mut cache: Vec<(f64, (f64, f64, usize))> = Vec::new();
        let mut get = |h: f64| -> Option<(f64, f64, usize)> {
            if let Some(x) = cache.iter().find(|x| x.0 == h) {
                return Some(x.1);
            }
            match (c.run)(h) {
                Ok(v) => {
                    cache.push((h, v));
                    Some(v)
                }
                Err(e) => {
                    println!("| {} | | {h} | | | {e} |", c.name);
                    None
                }
            }
        };
        for h in &c.grids {
            let h0 = grid_series(*h, 2);
            let (Some(f), Some(k)) = (get(*h), get(h0)) else { continue };
            for (q, fine, coarse, hand, stress) in [("peak stress", f.0, k.0, c.peak, true), ("movement", f.1, k.1, c.moved, false)] {
                if hand.is_nan() {
                    continue;
                }
                let err = (fine / hand - 1.0).abs();
                let step = (fine - coarse).abs() / fine.abs();
                rows.push((stress, err, step, h0 / *h));
                println!("| {} | {q} | {h} | {h0} | {} | {:.5} | {:.5} | {:.5} | {:+.2} | {:.2} | {:.2} |", c.name, f.2, fine, coarse, hand, 100.0 * (fine / hand - 1.0), 100.0 * step, err / step);
            }
        }
    }
    println!("\n### How often a band rule covers the hand value\n");
    println!("| quantity | rows | step only | max(step, 5 %) | max(step, 7 %) | max(1.5 step, 15 %) | max(step / (ratio - 1), 15 %) | largest error % |");
    println!("|---|---|---|---|---|---|---|---|");
    for stress in [true, false] {
        let r: Vec<_> = rows.iter().filter(|x| x.0 == stress).collect();
        let hit = |k: f64, fl: f64| r.iter().filter(|x| x.1 <= (k * x.2).max(fl)).count();
        let review = r.iter().filter(|x| x.1 <= (x.2 / (x.3 - 1.0).min(1.0)).max(0.15)).count();
        println!(
            "| {} | {} | {} | {} | {} | {} | {} | {:.1} |",
            if stress { "peak stress" } else { "movement" },
            r.len(),
            hit(1.0, 0.0),
            hit(1.0, 0.05),
            hit(1.0, 0.07),
            hit(1.5, 0.15),
            review,
            100.0 * r.iter().fold(0.0f64, |m, x| m.max(x.1))
        );
    }
}

fn film(sec: &[String]) {
    if !sec.iter().any(|s| s == "film") {
        return;
    }
    // Run as: for f in 0 1e-8 1e-6 1e-4; do S1A_FILM=$f s1a film; done
    let film = std::env::var("S1A_FILM").unwrap_or_else(|_| "default".into());
    let al = Material::builtin("AL6061-T6").unwrap();
    let (ri, ro, l, pr) = (5.0f64, 10.0f64, 6.0, 10.0);
    let m = testparts::tube(ri, ro, l, 96);
    let mut p = Problem::new(&m, al.clone()).pressure("inside", bx([-ri - 0.01, -ri - 0.01, 0.01], [ri + 0.01, ri + 0.01, l - 0.01]), pr);
    let pin = |name: &str, at: [f64; 3], axes: [bool; 3]| Support { name: name.into(), kind: SupportKind::Fix { region: Region::Near { points: vec![at], d: 0.8 }, axes } };
    p.supports.push(Support { name: "floor".into(), kind: SupportKind::Fix { region: bx([-ro, -ro, 0.0], [ro, ro, 0.0]), axes: [false, false, true] } });
    p.supports.push(pin("x1", [0.0, ro, 0.0], [true, false, false]));
    p.supports.push(pin("x2", [0.0, -ro, 0.0], [true, false, false]));
    p.supports.push(pin("y", [ro, 0.0, 0.0], [false, true, false]));
    match solve_on(&p, 0.5) {
        Ok(s) => println!("| tube under pressure | {film} | {} | {:.6e} | {:.4} | {} | {:.1e} |", s.solid_cells, s.displacement_at([ro, 0.0, 3.0]).unwrap()[0], al.s_xy / s.safety, s.stats.iterations, s.stats.true_residual),
        Err(e) => println!("| tube under pressure | {film} | {e} |"),
    }
    let m = reopenscad_geom::testkit::sphere(10.0, 64, 32, 0);
    let p = Problem::new(&m, al.clone()).fix("floor", bx([-10.0, -10.0, -10.0], [10.0, 10.0, -8.5])).force("top", bx([-10.0, -10.0, 8.5], [10.0, 10.0, 10.0]), [30.0, 0.0, -100.0]);
    match solve_on(&p, 0.5) {
        Ok(s) => println!("| ball pressed and sheared | {film} | {} | {:.6e} | {:.4} | {} | {:.1e} |", s.solid_cells, s.max_deflection, al.s_xy / s.safety, s.stats.iterations, s.stats.true_residual),
        Err(e) => println!("| ball pressed and sheared | {film} | {e} |"),
    }
}

fn main() {
    let sec: Vec<String> = std::env::args().skip(1).collect();
    beam(&sec);
    bracket(&sec);
    band(&sec);
    film(&sec);
}
